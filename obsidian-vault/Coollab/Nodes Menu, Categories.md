## TODO

- [ ] When a category is hovered it expands automatically (with a small expand animation) (and contracts back when we stop hovering) (we might not even need the Show More button anymore)
## Ideas

![[new categories ui.png]]
- [ ] NB: still need to design how the several presets show up in there. And do they show up as different results in search? (except the default preset). E.g. if we have a LUT node, with some presets (Sepia, Pink, etc.) it would be nice if they are almost considered as different nodes. (maybe we actually do create different nodes, because this behaviour is not what we want for all the presets of the color ramp for example)

- [ ] When searching, nodes and categories should be mixed:
![[search.png]]

In Remap node, since the number we input is almost always ranging from 0 to 1 already, maybe hide / put at the end the From Min and From Max params. Or create a second node with all the params, and the default one only has output range

Also find a better name for the Remap node

Oscillator's input should be called Time so that it animates automatically ([[Auto-map Time variables to Global Time❔]])

Oscillators should not have min / max params, to make sure we can always properly apply easing functions to them. Only at the end of the chain should you add a Remap node

Oscillators should all have a period of 1 by default. Or something nicer like 5 sec?
  
Oscillators and easing can also be applied to greyscale images, how do we indicate that in the nodes menu?

Hovering a node shows a preview of it ? So that for oscillators we could see the curve of the function, which is different from what we would see when setting it as the main node (it would be just a number, visualized as a color)

But then we might as well have a thumbnail under the node at all times? (But maybe only for certain nodes whose visualization is different from their output as main nodes)

We need to add all the basic math operations for vec2/vec3/vec4, and also a "Math Expression" node for each type? And what about matrices? Also bool operations. ~~They should probably be hidden behind an "Advanced" option~~ => No, just put them in the Math tab, this is hidden enough.

In the "Number" category next to time, we should have the Constant node

Rename Mosaic as Pixelate

Many patterns (Voronoi, Grid, etc.) could output both UVs for each cell, or the center of the cell, and then be used in two different ways (synthesize 2 nodes?) a "pixelate" and a "repeat". We could have a ton of different tiling patterns. Also a third output (when possible) is the cell ID (in 1D, 2D or 3D) (maybe always 3D, and some would have a Y and Z at 0 always?) It could allow for gradual / chaser effects, checkerboard pattern, etc.

Maybe we synthesize the 3 nodes (ID, Center, UV) by a few IFDEFs in the code of the node. And those "Center Generator", "UV Generator" etc. should be categories in an Advanced tab because people will usually not need to instantiate these nodes and will use the dropdown instead.

We could also synthesize Greyscale Patterns (or even Shapes) if we can output the distance to the borders of the tiles (if its normalized distance its nice for the patterns (but not nice for the shape)) How cool would it be to use any tile / pavement pattern as a Distortion Map?

Maybe Tile Patterns should be a single node with a single output pin, and depending on the context it outputs center, uv or ID. This would make it very easy to reuse the pattern: e.g. we want disks on a grid, each with a random radius:
![[rand disk.png]]
NB: in order for this to work, the RAnd per Tile must use the original UVs, not the ones modified by the duplicate node! This is a big problem! In some cases we can apply the per-tile effect after the duplicate, but not if we want to modify an input a node! Maybe the Duplicate nodes "outputs" (from a pin on the bottom?) the pattern it used, unaffected by the duplication, so that we can use it to drive params of previous nodes

Maybe the Tiling Pattern node always outputs a struct with all the info? That's simpler than ifdefs, but bad for performance (but necessary for effects that need several info. But do such nodes even exist?)

It would be nice if the baking node could save the struct for each pixel instead of just saving a color for each pixel.

Chaser effect based on the ID of a Tiling Pattern

"Stripes" tile pattern

"Crosses" pavement pattern

For nodes who have functions as inputs (e.g. an Image or a Blend Mode as an input) these pins could still show in the inspector, as a dropdown showing all the compatible nodes. This way we would only have 1 pixelate node and 1 repeat node, and they would have a dropdown to choose the tiling pattern. Also this would solve the problem of default images, each node could choose in its default preset which image to select in the dropdown by default. NB: The dropdown for an Image input should also show all the Shapes etc, all the compatible nodes (or maybe node, that's complicated and never useful in the cases that we really want the dropdown for, i.e. to choose a Blend Mode or a Tiling Pattern. Also that would be way too many entries in the dropdown in some cases). Maybe only enable this dropdown on some pins, where it makes sense.

BUT we still need to control the parameters of the "node" selected in the dropdown. Maybe simply put them below the dropdown? It would work well for the tiling patterns.

This dropdown would also be very nice for the displacement map.

Instead of a dropdown, maybe when we spawn the node we also spawn another node attached to its pin.

Option on the video player to ignore keyframes, that would create datamoshing

Actually, tabs are quite nice to separate the different "worlds" E.g. all the simulation nodes, the particles, the 2D, the 3D, meshes, point clouds (should be with particles? but also with meshes?), automation, note taking.

And when searching / limiting the categories because we dragged from a pin, then remove tabs and show all compatible categories

for "Join N Times" and similar nodes, instead of using an secondary output pin to control the things coming before it, which is complicated and requires math, instead we should have a "Point Set" as input and draw one shape on each point. Then we add this whole new category of nodes that create various placements for points (on a circle, on a grid, on any curve, etc., evenly spaced, or randomly spaced, etc.) and use these to drive all the "Instancing" nodes.

NB: for performance, ideally we use instanced rendering a draw quads on each point. But e.g. to blend shapes this is not possible. It will be fine for small amounts of points, but we need to add a perf warning. Also then the point sets integrate with particles so we can make them move etc ! And we can add so many effects on Point Sets! Also all the 2D transform will automatically work.

This solves my "bubbles" use case where i wanted bubbles moving randomly with random pictures of people in it! It's just an "Instancing" node, i can spawn and kill particles (and then use the point ID to randomly chose an image? We probably need a special "Instancing with multi-images" node to make it work :thinking:)

Do I do the same thing for feedback effects? Create many nodes with pre-built cool feedback effects? Still there is the problem to know when we save the image, and when we reuse it, it can't be a single node in the graph. Or maybe not. For a trail for example it would work perfectly (require an image with transparent background as input). We could also do Slit Scan, "Movement Detection (by subtracting a frame and the previous one)". But i dont quite like that it seems like users have no control their custom effects, are even composing two of these effects together. (But i really like that i don't need to think hard each time i want a trail) Maybe generalize slit scan so it works with any transform, and any mask. I guess we need both: some "prebuilt" feedback effects (trail), and a custom one where you can do whatever you want with the IN and OUT images.
To create prebuilt feedback effects, we need a special syntax in nodes code to indicate that we want an image from last frame, and indicate what we write back to it for next frame.

low level math and bool operators can also be in their own tab, not mixed with the common 2D operations. And in the "math" tab we would have columns for numbers, vec2, vec3, vec4, and bool (and int? and ivec2, ivec3, ivec4? and matrices?)

categories need both a long and short name: e.g. "Particle 2D force" can just be called "Force" inside the "particle 2D" tab, but needs the full name when it shows up in a search next to "Particle 3D force". Or maybe we always show the name of the tab next to the name of the category when searching? Then also Shape 2D / Shape 3D can both be renamed "Shape"

to choose which node is in which tab, we can just use folders again (and for columns too):

2D
 | Image
   | Image
   | Post Process
 | Shape
   | Shape
     | Disk
     | Polygon
   | Shape Modifier
   | Shape Blend
3D
  | Shape
    | Shape
      | Cube
      | Sphere
    | Shape Modifier
      | Twist

The hierarchy would be:
Tab > Family > Category > Node

Thats a lot of colors for all these kinds of nodes. Maybe icons are better? => Also they are a lot more intuitive than remembering colors by heart. How can we indicate the compatibilities ? Like the fact that a Shape can be put in a Image pin. Also I like colors because we identify them very quickly. Maybe different shapes of nodes to complement the colors?

Instead of "Noise Simplex", write "Noise: Simplex" its a bit nicer (looks a bit more like a natural sentence).

"Fractalize" node is a "Noise modifier"

"Checkerboard" is just a "Selector" that applies on every Tiling Pattern. Other selectors are: "Every other row" (or even inputs values to select N rows then leave M rows empty) "Every other column", "Diagonal" (Maybe they should be a single node with an Angle parameter)

Replace "Random 2D" with a "Random per tile" that applies to any tiling pattern
  
Use case: the colored squares that Lou applied on a video: just a "Square Grid" pattern, then "Rand per Tile", then "Color Ramp", then "Monochrome"

Use case: a grid of webcams, every other is flipped
![[flipped webcams.png]]

Greyscale pattern "Ripple"

yes we need gifs to illustrate certain effects (particles, transitions, etc.) They only play when hovered

Add "Dithering" keyword to Stippling node

Stippling should take the Noise as a param (once we can say that the default preset uses a White Noise)
  
"Disk" should have the "Circle" keyword, and vice-versa

UX test session for new nodes menu, and for the names of nodes: show images and ask participants to reproduce them (so I don't say any words that could give a hint as to the name of the node). Start the session with the usual user interview things: think aloud, etc. Ask Sam if he wants to do the session? And IMACs (during ptut, find people who want to take a break). Offrir viennoiseries et stickers.
- Image + Contrast (is "Color Correction" a good category name?)
- Cube + Repeat (is 3D section easy to find? what word do people use for "Repeat"?)
- Grid of webcam (do they find Webcam? how do they call Grid?)

forbid having two nodes with the same name? even across categories, and even across .clbnode files and custom nodes registered in coollab (comment / frame):
- This is less confusing for users, instead of seeing two nodes with the same name (but it also makes sense that our two "Glow" nodes are both called Glow, they do exactly the same thing but on different input types)

Identify nodes by name only? This would allow to reorganize categories without breaking existing graphs. (but do we want to change categories often anyways?)

Category : "detection" (containing green screen, media pipe, etc)

[[Automatically assign a category to nodes]]

Mix Colors first when browsing from a dragged colour or radiance wire (8a, `335-Colour Spaces.md`): searching already ranks it first (`Taken`), but browsing opens the Images tab on Modifiers, while Mix Colors is under Other > Color. Options:
- Mix Colors a modifier (`a` playing `modifier.input`), with a default function for `a`: changes its unwired preview.
- Open the menu on the tab holding an entry taking the wire into its main input.
- A "suggested" strip above the tabs for any dragged wire - recommended: serves every type, not only colours.

A scene with no archetype - since 358 only an ISF without one derivable and the built-ins listed under "Archetypes" below, every Brick declaring one - "fits" a dragged wire through whichever input first accepts it, a side input included (the generic Mix took a colour into `t` as luminance); `Taken { IntoItsMainInput, IntoALaterInput }` only ranks around it. A main input every scene declares?

## Imported ISFs' categories

- An imported ISF brings whatever categories its author wrote (VDMX's "Blur", "Stylize", "Color Adjustment", "Geometry Adjustment", ...), each its own box after the menu's families (`MENU_CATEGORIES`, `338-Shipped Library.md`). Open design:
	- A synonym table mapping the common ISF categories onto our families, dropping those the tabs already say ("Generator", "Transition"), unknown ones kept as their own boxes?
	- A user override on top: a sidecar's categories *replace* the declared ones (today they join them), set from the UI?
- A group box's header takes its tab's colour (`group_box_family`), while a greyscale entry in Images is grey once placed (`339-Shapes Tab and Type Colours.md`): a box mixing greyscale and colour entries has no one colour. Should each tile show its entry's own family?

## Archetypes

- Six built-in scenes have no archetype, listed under a `TODO(Library)` in `built_in.rs` (`every_built_in_scene_but_the_listed_ones_has_an_archetype`): Image Pixels, Plot, Color Plot, Every, Flip Flop, On First Frame. Which one each takes moves it in the menu and changes its main pins (Plot's curve becoming a subject). Flip Flop, an event into two events and a Bool, fits none: the "router" of [[Control Flow Nodes]]?
- Distance to Shape moved from Modifiers to Renderers once a modifier's tab was derived from its types (`358-Renderer and Analyzer Folded into Modifier.md`): a shape's signed distance into a Number, an image once lifted. Is Renderers where a user looks for it, or should a shape into a number be filed elsewhere?
