# Grouped Blend and Transition

*2026 December 13*

Step 2 of the library plan. Coollab ships many interchangeable ways to blend two colours (Normal, Multiply, Screen...) and to go from one to another (Mix Colors), and a user picking one should place "a blend", then pick the mode. Each mode stays a library entry of its own. A UiNode whose scene plays the Blend or Transition archetype on colours (a `Color` or a `Radiance`), single values or ImageFunctions (`coollab_scenes::group_of`), is a grouped UiNode: titled "Blend (Multiply)" and listed so in a search, its implementation picked from a dropdown in the Inspector (`PickImplementation`), the menu browsing one "Blend" tile that places Normal. Decided with the user on 2026-12-12 and 2026-12-13.

## Alternatives considered

**A UiNode picking its implementation, vs a Blend Brick taking the mode as a function input.** One "Blend" Brick with an input `mode: (Color, Color) -> Color`, fed through the function picker, would have needed nothing new in the editor. Refused: two parameters of one type are told apart only by position, since roles live on slots and not on a function type's parameters, and the picked mode's own inputs (an opacity) would hide on the UiNode the input owns.

**The group derived from the scene's roles, vs a new UiNode kind storing the archetype and the picked entry.** The new kind is explicit, but it repeats what the scene's roles already say, needs a document format bump, and leaves two shapes for "a placed Multiply", today's Over and Screen UiNodes among them. Derived, nothing new is stored: projects that hold Over or Screen open as grouped UiNodes. The cost is that the grouping is worked out each time, and an author keeps a blend out of the group only by its types: shape blends (Union) and number blends (Mix) are never grouped, since the effects differ in kind.

**Switching moves wires by archetype part, vs by slot id.** Implementations name their main pins as they like (Normal's `over`, a Brick's `top`), so `PickImplementation` moves a wire to the pin playing the same part, and keeps an input's value only where an input of the same id and type exists.

**Named after the entry, vs "Blend" alone.** The user asked for "Blend (Multiply)" on the canvas and in a search hit, so the picked mode shows without opening the Inspector; a label the user set still wins.

**Colour only, vs generic over `ColorOrRadiance`.** The plan made every blend mode generic, but a Brick's generic slot is read in whatever encoding its binding brings and refuses a declared `space` or `alpha`, while a blend mode's formulas need one known encoding (premultiplied, linear). Letting a generic slot declare the encoding its code reads was the alternative; the user chose `Color` only for now, so a `Radiance` is turned into a colour before it is blended. The group itself still takes a `Radiance` blend, as the plan decided, should one be written.

**Blending in linear sRGB, vs in gamma-encoded sRGB as image editors do.** Kept linear, as Normal and Screen already were: physically right for light, softer than Photoshop's Multiply and Overlay. Not discussed with the user beyond being reported.

**The mode files' ids.** An id is permanent and unique in its package, and many modes' names are wanted elsewhere: the planned number blends' Add, Subtract, Multiply and Divide, the shape Difference already shipped, a colour generator's Color, a colour adjustment's Hue. Rather than guessing which will collide, every new mode is a file named "<Mode> Blend" declaring `name: "<Mode>"`. Normal kept the id `Over` and Screen its own, already shipped.
