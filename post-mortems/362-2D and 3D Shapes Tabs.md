# 2D and 3D Shapes Tabs

*2026 December 13*

Step 3 of the library plan. The import of Coollab v1's nodes brings dozens of 3D shapes (Sphere, Box, Torus, the 3D modifiers) beside the 2D ones, which would have shared one Shapes tab (`339-Shapes Tab and Type Colours.md`). `MainTab::Shapes` became `Shapes2D` ("2D Shapes") and `Shapes3D` ("3D Shapes"), told by the dimension of the position a shape is a function of; decided with the user on 2026-12-12.

## Alternatives considered

**"2D Shapes" and "3D Shapes", vs "Shapes" beside "3D Shapes", vs one "3D" tab.** Keeping "Shapes" for the 2D ones made the pair read as shapes and their exception. A "3D" tab for everything 3D (the shapes, the renderer, later meshes) would gather entries of unrelated kinds and split the shape modifiers that work in both dimensions away from either. Both tabs are named by their dimension.

**What works on both dimensions listed in both tabs, vs in the 2D one.** A modifier or a blend of a single distance (Outline, Union, Soft Shape) works on a shape of either dimension, so it is listed in both, as a position modifier already was in both Images and Shapes. A modifier of a `Position3D` is listed with the 3D shapes only, not with the images: ~~a function of a 3D position to a scalar is an image (a volume of grey), but a user deforming one looks for it with the shapes.~~ Images are 2D, the user decided: any function of a 3D position - a 3D noise, a volume of grey, included - is listed with the 3D shapes, and so is what deforms 3D space. A Brick following the dimension, read in 2D for its spots, is listed with the 3D shapes wherever it is with the 2D ones (`Interface::follows_dimension`).

**A colour of its own for 3D shapes, vs the 2D shapes' green.** The tabs are told apart, and so are the wires: a function of a `Position3D` to a distance cannot be wired where a 2D shape is read. Its colour was searched as `type_look.rs` asks, against every other family under every vision of the colour-blindness test: a mauve in both themes, `#905888` in the dark one and `#603068` in the light one, the purple-to-magenta hues far enough from the Text family's at each theme's lightness. The search's first pick for the light theme, an indigo, was refused: a 3D shape would then change hue with the theme. A teal, kin to the 2D shapes' green, was sought first: the search held to bluish greens returned a pale blue and a navy, closer to Images' blue than to any teal. A single distance keeps the 2D green: it is no function of either position.
