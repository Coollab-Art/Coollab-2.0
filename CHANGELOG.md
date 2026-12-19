# Changelog

Each version starts with its **Highlights**, a few lines for users on what changed for them, then **All changes**, then its **Contributors**. A version's section is the description of its GitHub release.

- ✨ new feature
- 🟦 new node, or a change to a node
- 🤏 small improvement
- ⚡ performance
- 💥 breaking change (a project or a habit that needs adapting)
- 🐛 bug fix

## Unreleased

### Highlights

### All changes

- 🐛 On a computer rendering without a graphics card, a Switcher layer crossfading between two images no longer freezes or crashes Coollab: the shader reading them was so big that Windows' software renderer took minutes to compile it.

- 🐛 A Switcher scene can be placed in a node graph, like any scene you make, and in a cell of another Switcher: the nodes menu did not list it.
- 🤏 A project's last scene can be deleted: the canvas then offers the scenes to add, and the project stays empty when opened again.
- 🐛 A transition scene of your own picked for a Switcher's layer crossfades, in a project saved before too: the switch cut instantly, the layer still reading the output of the transition it replaced. A blend scene of your own picked for a layer failed with an internal error, for the same reason. A new version of a library scene renaming its output no longer drops what it feeds: a function picked for an input keeps feeding it, and a wire out of the renamed output follows it.
- 🐛 A Switcher's clips get the default functions and tables of their inputs, as a node does: a clip whose scene has a function input placed nothing there before, so some clips of projects saved with 2.0.0-alpha.6 look different.
- 🐛 Adding Color over Life to a particle scene works again: it failed with an error about the nodes placed for the inputs of others.
- 💥 A particle rule of your own taking a function that returns a colour must say the colour `space` its code reads it in, as a Brick's input already must: the rule shows an error until it does.
- ✨ For Brick authors: an input can read the render size, its aspect ratio, the date or the tick progress the node is shown at, as it reads the time - `{id: "size", type: "Size2D", role: "render_size"}`, `{id: "aspect_ratio", type: "Number", role: "render_aspect_ratio"}` - with no node to wire into it. It shows as a dimmed pin that a wire can override.
- 🟦 A graph can read the aspect ratio it is rendered at with a Render Aspect Ratio Input, as it reads the render size with a Render Size Input. A project using it opens only in this version or a later one.
- 💥 A Brick input reading the time, the render size or another value its caller fills can no longer declare a `default`, a `widget` or how it is edited, which nothing ever read: the Brick shows an error until they are removed.
- 🐛 A graph using Audio Levels can be placed in another graph: it failed with an internal error saying the scene reads the audio it does not declare.
- 🐛 A MIDI or virtual control can no longer be mapped onto the default of an Input node, which the nodes and Switcher clips already placing its scene don't read: a button said the preview does not read it, and a slider changed nothing. The refusal says to map the input of the node or the clip placing the scene, or to use a Value node for a value a control drives inside it. A mapping made that way in an earlier version shows as broken.
- 🟦 Vignetting follows the image's shape, as in Coollab 1: an ellipse reaching its four edges alike instead of a circle, so a wide image darkens less at its sides than before.
- 🤏 Fewer freeze reports to send: a freeze like one already reported in the session is no longer offered again, and a freeze caused by a heavy preview just after a project opens is no longer offered at all.
- 🤏 An image input that is not what a node works on - a mask, a flow, Fluid Simulation's Forces - is transparent until something is plugged into it, instead of a Checkerboard: a Transparent node, which you can also place yourself. The image an effect works on, and a transition's or a blend's two images, still show a Checkerboard and a Radial Gradient. An image Input of a scene you make that plays no role is transparent too. In a project made with an earlier version, such a node says the project holds no Transparent until it is placed again from the library.
- 🤏 The cursor becomes a pointing hand over everything you can click - checkboxes, dropdowns, collapsing headers, the Switcher's cells - not only over buttons.

## 2.0.0-alpha.6 Switcher

### Highlights

- **The Switcher is back**: a scene of its own, a grid of clips in layers like Resolume's - click a cell or press a pad to switch, crossfading through the transition you pick, each layer blended over the one below.

### All changes

- ✨ The Switcher scene: rows of layers, columns of clips, each cell showing its scene's thumbnail. Click a clip, or map a controller's pad to it, and its layer crossfades to it through the layer's transition; Clear fades the layer out. Each layer has its own transition, blend and opacity, and clips can be dragged between cells - onto another clip, the two swap - layers and columns added, moved, renamed and removed.
- ✨ Each clip of a Switcher keeps its own time, and what it does while hidden is yours to pick: resume where it left, start over as if just placed (its trails and particles emptied), keep its time going, or keep running unseen. The preview's pause, speed and Reset time reach every clip, and a crossfade pauses with them.
- ✨ A controller mapped onto a value of a Switcher's clip drives it only while that clip is shown, and picks the value up again when the clip comes back; a mapping onto a scene the preview shows nowhere drives nothing.

### Contributors

- Jules Fouchy

## 2.0.0-alpha.5 Audio

### Highlights

- **Audio is back**: Audio Levels makes anything move to the music - a disk pulsing on the kick, a colour following the highs - and the Spectrum and the Waveform draw what you hear, as bars or a line.
- **A curve draws itself**: wire a curve, or a function of a number such as the Spectrum, straight into a shape or an image, and it is drawn as a line.

### All changes

- 🟦 Audio Levels, in the Math tab: how loud each band of frequencies is, from 0 to 1, rising and falling as smoothly as you set - Volume, Bass, Mids and Highs to start with, and as many bands as you add, each with its center and width, which you drag over the spectrum you hear in the Inspector.
- 🟦 Spectrum and Waveform: what you hear as a function of a number from 0 to 1 - the level of each frequency, from 20 Hz to 20 kHz on a logarithmic axis, or the last tenth of a second of sound, from its oldest sample to its newest - to plot or to feed anything taking a curve.
- ✨ A music file as what the project hears: pick it in the Audio window, or drop it onto the graph - a big one asks whether to copy, link or move it, as a big video does - and it plays on your speakers, the preview following the song - paused, moved and sped up with it, its pitch too - and, past its end, looping or falling silent.
- 🤏 The Audio window remembers the audio input device itself, not just its name: two microphones of the same model are told apart and numbered, and a device the system renames is still found.
- 🟦 Bars: a function of a number drawn as a shape, a bar per value, such as the Spectrum as an equalizer. Function to Curve then Curve to Shape draws one as a line, such as the Waveform as an oscilloscope.
- ✨ A curve, or a function of a number such as the Spectrum or the Waveform, wires straight into a curve, a shape or an image: the wire goes through Function to Curve and Curve to Shape on its own, their thickness and samples set in the wire's Inspector, where a button turns them into nodes of their own. A function of a number already wired into a shape, a colour or an opacity is now drawn through them: a project doing so looks different.
- 💥 Function to Curve reads the function wired into it from 0, at x = -1, to 1, at x = 1, as the oscillators, the Spectrum and the Waveform are read, instead of from -1 to 1: a project using it looks different.
- 🤏 Many more wires plug, each type converted through its plain numbers: a number into an angle (in turns by default - 0 to 1 a whole turn - or in degrees or radians), a time into an angle, a length or a distance into a number, a vector into a position or a direction (made of length 1), a colour into its three or four channels and back, in a colour space picked on the wire (sRGB by default). The wire's Inspector shows a picker for each side of a conversion, such as the unit a time is read in and the one an angle is read in. A single distance value plugged into a number reads as its distance; a shape still reads as what it draws.
- 🤏 The Math nodes (Add, Multiply, Mix and the others) take a Time Point, an Integer, a Bool or a Direction too, read as a number or a vector.
- 🟦 Three particle rules from Coollab 1 are back: Init Velocity Away from Point (an explosion out of a point, or into it), Set Max Speed, and Init Position on Curve, its particles born along any curve.
- 🟦 Drop and Liquid Warp have a Speed, which stills them at 0.
- 🤏 Difference and Engrave label their two shapes, the one cut and the one cutting; Glow and Chromatic Aberration take as many samples as you type.
- ✨ A scene that crashes the GPU pauses the preview, the project reopened included, instead of crashing it again and again and freezing the computer: make the scene lighter, then click "Resume the preview".
- 🤏 Importing files or a folder says which files did not come in and why - a format Coollab does not read, a second song, a file that could not be imported - where before they were left out silently. A message listing several failures shows each on its own line.
- 🐛 A project kept on Google Drive or another cloud drive opens again, and a project can be saved into a folder that holds only what the drive or the system added to it (`desktop.ini`, `.DS_Store`).
- 🐛 Tint Shadows and Highlights, Monochrome, Chroma Key and Shape Debug work: placing one showed an internal error, and their colour could not be set.
- 🐛 Polar Coordinates' vertical scale works: a project that had changed it looks different.
- 🐛 A preview of a few frames per second no longer reports the UI waiting behind it as a freeze to send us: the slow preview status already says what costs.

### Contributors

- Jules Fouchy

## 2.0.0-alpha.4 Live

### Highlights

- **Coollab 1's nodes are back**: its shapes, noises, colour effects, transforms, curves and math, and a Math Expression node that turns a formula you type into a node.
- **Play it live**: a bar under the preview plays, pauses, speeds up and scrubs through time, and MIDI controllers drive it like any other value.
- **MIDI controllers are back**: map a knob, a fader, an endless encoder or a pad to any value from its right-click menu, the preview's speed and play included, and play it live.
- **Videos are back**: import a video file, drag it in, or pick Import Video File in the nodes menu, and it plays with the preview's time, smoothly even far into a long clip.
- **Blend modes**: one Blend node, its mode picked among Normal, Multiply, Screen, Overlay, Soft Light, Color Dodge, Hue and a dozen more, its wires kept as you switch.
- **Colour effects keep transparency**: Invert Color, Color Ramp or any other colour effect over a logo leaves its transparent background transparent, through as many effects as you chain.
- **Breaking**: projects opened in this version no longer open in 2.0.0-alpha.3, durations set in older projects open far too long, and taking the library's new Rectangle or Sine changes how they draw.

### All changes

- 🟦 Coollab 1's shapes are back: Polygon, Star, Moon, Segment, Cairo Tiling, Mask to Shape, Invert Shape, Round Corners, Engrave, Intersection Border, Shape Glow and Shape Debug. Union, Intersection and Difference pick their edge - sharp, smooth, bead, slope or stairs - and replace the Smooth ones.
- 💥 Rectangle's dimensions are its whole width and height, no longer half of them, and Extrude is renamed Inflate: a project taking their new version draws its rectangles half as big.
- 🟦 Coollab 1's greyscale nodes are back: Color Component (a colour's lightness, chroma, hue or alpha), White Noise, Simplex Noise, Voronoise, Worley Noise, Mandelbrot, Sparkle, Stippling, Greyscale Halftone (adaptive cells included), Square Wave and Spikes, both going from 0 to 1.
- 🟦 Coollab 1's colour effects are back: HSL Adjustments, Tone Gains (Coollab 1's Filter Tone), Tint Shadows and Highlights, Posterize, Sepia, Monochrome, Chroma Key, Vignetting, Film Grain, Glow, Channel Split (Coollab 1's RGB Split), Chromatic Aberration and Glitch, and Flare draws a lens flare to lay over an image. Bichrome repaints an image with two colours, mixed in the colour space you pick, as Channel Split and Chromatic Aberration split an image's channels in it.
- 🟦 Coollab 1's transforms are back: Flip, Skew, Pixelate (squares, triangles or hexagons), Kaleidoscope, Symmetry, Star Symmetry, Fisheye, Bulge, Perspective Warp, Circular Inversion, Mobius and Joukowsky Transforms, Julia, Repeat, Hexagonal Tiling, Mirror Repeat in Circle, Liquid Warp, Screen Shake, Dithered Blur and Drop. Rotate turns around a center of your choice, and Scale zooms around one, scaling the right way.
- 💥 Sine takes Coollab 1's settings back: a period, and the minimum and maximum it goes between, from 0 to 1. A project's Sine taking its new version loses its frequency and amplitude.
- 🤏 Film Grain, Glitch, Simplex Noise, Liquid Warp, Screen Shake and Drop move with the time on their own, with no time to wire into them.
- 🟦 Coollab 1's curves are back, in a 2D Curves tab of their own, their pins a colour of their own: Circle, Spiral, Fermat Spiral, Lemniscate, Lissajous, Bezier Curve and Function to Curve; Curve Portion and Displace Curve change one; Curve to Shape and Curve Web draw one as a shape. An input taking a curve holds a Circle until something is wired into it.
- 🟦 Coollab 1's math is back, in the Math tab: Add, Subtract, Multiply, Divide, Power, Min, Max, Abs, Clamp, Exp, Log, Wrap and Map Range work on a number, a vector or a greyscale image alike; Cos, Tan, Length, Get X, Get Y, Is Equal, Is Greater, And, Or and Not too.
- ✨ Math Expression: type a formula, `a * sin(b)`, and each name it reads becomes an input. It runs per pixel like any node, and returns a number or a vector.
- 🟦 Displacement Map is back, and Heightmap to Displacement turns a greyscale image into the field it moves each point by: down the slopes of a noise by default.
- 🟦 Combine Color's hue goes round the colour wheel: dragged past 100% it comes back to 0%.
- 🤏 Fewer tooltips on the shipped nodes: an input keeps one only where moving its value would not show what it does.
- 🤏 The nodes menu's Shapes tab is now 2D Shapes, beside a 3D Shapes tab for the 3D shapes (Sphere, Gyroid, Tunnel) and their renderers; what works on a shape of either dimension, an Outline, is listed in both. A 3D shape's node and wires have a colour of their own.
- ✨ One Blend node for every way to blend two colours or images: pick the mode in the Inspector, Normal, Multiply, Screen and the others, and the wires stay plugged. Searching a mode lists it as "Blend (Multiply)", and a Transition node groups Mix Colors and the transitions to come the same way.
- 🟦 The standard blend modes: Multiply, Darken, Lighten, Overlay, Hard Light, Soft Light, Color Dodge, Color Burn, Difference, Exclusion, Hue, Saturation, Color, Luminosity, Add, Subtract, Divide and Linear Burn. They blend in linear colours, so Multiply and Overlay look softer than in image editors.
- 🟦 Over is renamed Normal, and projects using it open with it.
- 🤏 A node's main input and output are drawn as arrows and no longer labelled "Main": a blend's two inputs read Over and Under, a transition's From, To and Progress, whatever the node calls them.
- 💥 For Brick authors: a function type lists its parameters' types only, `parameters: ["Position2D"]`, and a function's code names its arguments as it likes. The older `{id: "p", type: "Position2D"}` form still loads.
- ✨ Colour effects keep an image's transparency: Invert Color, Color Ramp or any other node changing a colour, wired after an image with a transparent background, keeps that background transparent, through as many effects as are chained.
- 💥 A wire no longer has an Alpha setting: a colour losing its transparency into a node that takes none is shown over black, or loses it as that node says. A wire set to show its colours over another colour in an older project shows them over black.
- 💥 For Brick authors: renderers and analyzers are modifiers now (`modifier.input`, `modifier.output`), listed under Renderers or Analyzers by their types. A Brick must declare the roles of a whole archetype, or it doesn't load. The `renderer.*` and `analyzer.*` roles of older Bricks still load, with a warning to rename them. A colour effect no longer copies its input's transparency by hand: it is carried on.
- 🟦 Plot and Color Plot are listed with the Renderers, and Image Pixels with the Analyzers.
- 🐛 An image without transparency is opaque black past its edges where its Outside is Transparent, instead of transparent there.
- ✨ MIDI controllers drive any number, integer, checkbox, dropdown or event: right-click a value in the Inspector, pick Map to a controller, and move a knob, a fader or a pad. A knob picks the value up when it passes it, so nothing jumps after a mouse edit. Mappings are saved with the project and undone like any edit; the Controllers window (View menu) lists them, with their range and what a button does.
- ✨ Learn mode, in the Controllers window, maps many values in a row: click a value in the Inspector, move a control, then the next.
- ✨ The virtual controller (View menu), 8 sliders and 8 buttons, tries mappings without a controller.
- ✨ The preview's speed, play and pause, and reset time can be mapped to a controller too: right-click them in the bar under the preview, or use Learn mode. A fader on the speed spans 0.1x to 10x, real time in its middle.
- ✨ Endless encoders work: Coollab tells them from knobs as you turn them, whichever of the three usual conventions they send, and the Controllers window lets you set it by hand, once for the control: every value it drives reads it alike.
- ✨ The Controllers window lists a MIDI controller that could not be opened, another app holding it for instance, with why and what to try.
- ✨ A mapping onto a value whose slider is logarithmic (a radius, a size) is logarithmic too, so a knob spends its travel where the slider does; the Controllers window switches a mapping between linear and logarithmic.
- ✨ Double-click a node to wire it into its scene's output, such as a generator scene's Image.
- 💥 "Preview this node" is gone from a node's menu: double-click the node to wire it into the scene's output and see it.
- 💥 Projects made with 2.0.0-alpha.3 open in this version, but once opened here, 2.0.0-alpha.3 can't open them any more: everyone sharing a project needs to update.
- 💥 A duration or a time set in an older project (Every's period, a delay) opens far too long: set it again. A Brick's time inputs are written in seconds, and declare no precision.
- ✨ Video files (mp4, mov, webm, mkv, ...) are nodes: import one, drag it into the graph, or pick Import Video File in the nodes menu. It plays with the preview's time, or at a time you wire into it, and its Ending says what it shows before its start and after its end: it loops, holds its first or last frame, or shows nothing.
- ✨ A duration or a time, like Every's period, is edited in the Inspector: shown as `13m 41s`, dragged, or typed with units, `2m 30` for two minutes and a half or `1h`.
- ✨ A bar under the preview plays and pauses it (also with Space), sets its speed, resets its time to 0, and shows its time: drag it forward and the scene runs ahead as if time flew, drag it back or type a time to jump there. Paused, particles and feedback trails freeze, your edits still show, and a Trigger fires once it plays again. Reopening a project comes back to where its preview was and whether it played, for you only: your collaborators' previews play on their own. The speed is the project's: saved with it, shared with collaborators, and undone like any edit.
- 🤏 A big video or CSV file can be moved into the project or left where it is, instead of copied, as an image already could.
- 🤏 Importing a big file shows its size, lists copying it as the first choice, and explains what each choice costs: copying takes the disk space twice, leaving it in place breaks the project if the file moves, moving it takes it away from where it was. The Clean up dialog's sizes read in KB or GB too, not only MB.
- 💥 The preview and exports show an image as any node reading it sees it: its Outside fills what lies past it (mirrored, repeated...) instead of always transparent bars, and an image wider than the frame fills its height and is cropped at the sides instead of shrunk to fit. Projects outputting an image straight away may look different.
- 🐛 An image shown smaller than its size is sharp, instead of blurred when shrunk a little or shimmering when shrunk a lot: in the preview, in exports, and in every node reading it.
- 🐛 The preview is sharp at any display scale, instead of slightly blurred when it fell between two screen pixels.
- 🐛 The text on a wire's badge, such as a conversion's, stays sharp when zoomed in instead of blurry.
- ✨ A shape wired into a number or a length, like Smoothstep's input or a Checkerboard's Size, gives its coverage, 1 inside and 0 outside with a smooth edge: what it shows when wired into a colour.
- 🟦 New node Distance to Shape, with the Renderers: a shape's raw signed distance as a number, negative inside, in 2D and 3D, for when you want the distance rather than the shape.
- 🐛 A Value node wired into a node storing the image it reads, like an ISF filter, fills that image with its value, instead of failing to build.
- 🐛 A conversion chosen on a wire carrying an image (an HDR image shown as colours, colours read as numbers) works whatever node it goes into, and an image converted into a node storing it keeps every one of its pixels. An HDR image read by an effect is shown as colours after it is filtered, so a bright sun glows a little wider than before.
- 🐛 A graph whose output is an ISF, placed in another graph, plugs into a number input, like Color Ramp's `t`, instead of failing to build.
- ⚡ A graph outputting an image, placed in another graph, is computed by the nodes reading it instead of first drawn into an image at the preview's size: sharper, and cheaper. It is still drawn into an image when the graph has a resolution scale of its own.
- 🐛 An ISF wired into an input taking a colour per number without transparency, like a raymarcher's palette, builds, its transparency removed as that input says.
- 🐛 Color Ramp and Palette placed alone, or wired into a scene's output, show their whole gradient from left to right, instead of only their first colour: with nothing wired into their `t`, it is a Linear Gradient. Their `t` is now a function picker, like an image input, instead of a slider: updating one placed in an older project replaces the `t` you had set with the Linear Gradient. Passed as a function of a number, by Color over Life for instance, it places nothing into its `t`, which no longer shows the controls of a Linear Gradient that did nothing.
- ✨ Color Ramp extends its gradient beyond its first and last colours as its new Extrapolation says: held at the nearest colour, as before, repeated, or repeated back and forth, like Keyframes.
- ✨ Palette has an Extrapolation too, for `t` beyond 0 to 1: Repeat by default, which looks as it did, Clamp to hold its end colours, or Ping Pong.
- 🤏 A Brick's dropdowns show their options as words, as its inputs are named: Ping Pong, Centered, Disk, instead of `ping_pong`, `centered`, `disk`.
- 🐛 A node's performance badge stays shown instead of flashing on and off when its work is done inside the node it is wired into, like a Voronoi plugged into Mix Colors.
- 🤏 Color Ramp's colours are edited as in Coollab 1: a click on the ramp adds a random colour there, "+" adds one in the middle of the widest gap, and "-" or dragging a mark well below the ramp deletes one (dragging it back up before releasing keeps it). The added colour is selected so the colour picker edits it, and a colour is always selected while there is one. The marks look like Coollab 1's, houses whose roof points into the ramp; "+", "-" and the selected colour's settings share one line under them; and a "?" in the corner tells how to use the ramp.
- 🐛 Color Ramp's colours: a click on a mark selects it, a mark dragged stops at either end of the ramp instead of going past it, the ramp no longer shows a line of transparency along its top, and the selected colour's settings no longer flash when a colour is added.
- 🐛 Deleting a Color Ramp colour (or any key of a gradient or a curve) no longer flashes an error for a frame, and an edit of its colours shows a frame sooner.
- 🐛 While a file loads, the preview keeps showing its last frame whole, instead of a frame mixing the file's old content with your newer edits, which could flash an error. What comes after a loading file, such as a slider you move meanwhile, updates once the file is loaded.
- 🐛 Particles, a Table or an image too large for the graphics card, such as one particle on each pixel of a big image, say so and ask for a smaller one, instead of failing with an internal error.
- 🐛 A grey taken into Oklch has a hue of 0 on every computer, so giving it some chroma turns it the same colour everywhere.
- 🐛 Kuwahara gives the same image on every graphics card.
- 🟦 New node Spawn from Image: scatters particles over an image, more where it is opaque, each taking the image's colour where it lands, once at the start or each time an event fires.
- 💥 Spawn from Table is no longer in the nodes menu: spawning every row of its Table at every frame, it easily filled the graphics card. Projects that use one keep it.
- 🟦 New node On First Frame: an event firing once, when the preview starts or restarts.
- 💥 Spawn Burst on Event bursts once at the start unless another event is wired into it or picked for it, instead of waiting for one. Its Burst no longer shows a Trigger button. Projects keep their Spawn Burst as it was until they take the library's new version.
- 🐛 Particles that keep being born and never die stop multiplying once the graphics card is full, with a warning, instead of running it out of memory and freezing Coollab.
- 🐛 Closing Coollab no longer hangs now and then.
- 🐛 A project no longer warns, at random, that some changes made elsewhere could not be read.
- 🐛 When the graphics card runs out of memory, the preview stops and shows the error until you change the graph or restart it, instead of freezing Coollab trying again at every frame.
- 🐛 Projects made with 2.0.0-alpha.1 open, instead of failing with an internal error. A project this version can't open is left as it was, so the version that made it still opens it.
- 🐛 Sending the report Coollab offers after it closed unexpectedly works without writing anything, instead of being refused.
- 🐛 Coollab no longer reports itself frozen when it was waiting for a slow preview, or coming back after its window was hidden.
- 🤏 When the preview is slow, its warning offers to render the costliest node at half its resolution.
- 🐛 Emoji show in colour in text fields too, and a compile error draws its box lines instead of empty squares.
- ✨ An Audio window, in the View menu, picks the audio input an audio-reactive ISF hears among the devices plugged in, or the system's default, and shows its level. The choice stays on this computer, out of the shared project. A device unplugged is opened again once plugged back.
- 🤏 The microphone is opened only while something hears it, so a project without audio asks for no microphone permission. A paused preview keeps hearing the moment it paused on.

### Contributors

- Jules Fouchy
- Talia'Kah
- javelfraise

## 2.0.0-alpha.3 Modulation

### Highlights

- **Animate any ISF**: wire a Sine, a curve or an image into any of an ISF's numbers - an image varies it across the picture.
- **Nodes that show what they do**: an unwired image input shows a Checkerboard, a transition or a blend two different images, and colours along a number a Color Ramp, instead of transparency.
- **Up to 40 times faster** effects reading a heavy generator many times per pixel, such as Bilateral Filter on a noise.
- **Truer particles**: a particle resting against a wall or in a pile has its true speed, and Bounce in Bounds can stop it against a side.
- **Quicker wiring**: double-click a node to wire it into the output, a new Over node stacks images as layers, and a Number wires into a Duration.
- **Breaking**: projects opened in this version no longer open in 2.0.0-alpha.2, and a project's Bounce in Bounds, Particle Collision, Constrain to an SDF and Wrap nodes need updating from the library.

### All changes

- 💥 Projects made with 2.0.0-alpha.2 open in this version, but once opened here, 2.0.0-alpha.2 can't open them any more: everyone sharing a project needs to update.
- ✨ A Number wires into a Duration, in seconds by default, or in milliseconds, minutes or beats, chosen on the wire.
- ✨ Any number of an ISF can be driven by a Sine, a curve or an image: an image wired into one varies it across the picture, read at each pixel. A number an ISF's vertex shader reads takes a Sine or a curve, but not an image, and a number an ISF sizes one of its buffers with takes none of them yet.
- 🤏 In a scene picker's dropdown, the arrow keys and Enter pick a scene, as in the nodes menu's search, and the list keeps its height while you search.
- 🤏 When nothing is plugged into the Output node, the preview says so, with a "Show me where" button that brings you to it.
- 🤏 The spinner shown while the preview compiles sits in its centre, on a dark backdrop.
- 🤏 The nodes menu leaves more of the window visible, colours its tabs by kind, and always opens on the same tab instead of the one last used. Particle renderers are only offered in a particle scene.
- 🤏 Every pin is round again.
- 🤏 The Edit menu is gone: undo, redo, copy and paste stay on their keys.
- 🤏 A particle scene placed in a node graph no longer shows the particle attributes it drives.
- 🐛 The Nodes, Preview, Inspector, Project and Table windows can no longer be closed.
- 🐛 A selected Input, Output or Value node's outline no longer leaves a gap around it, and a selected wire keeps its outline while hovered.
- 🐛 A number field's fill no longer spills past its rounded corners near its minimum.
- 🤏 A number already outside its slider's range drags from where it is, instead of jumping back into the range, and still stops at the range's other end.
- 🤏 A scene is deleted from its tab's right-click menu, which also renames it, instead of a close button that read as "close the tab"; the notice that follows undoes the deletion.
- 🤏 The feedback dialog refuses an email address that isn't one, instead of failing to send, and a refused report says why.
- ⚡ An effect reading a heavy generator many times per pixel, such as Bilateral Filter reading a noise, renders it once and reads the result instead of recomputing it at each read: up to 40 times faster. Its image may differ slightly at the frame's edges.
- ⚡ Converting an image into a new format no longer freezes the window for half a second the first time.
- 🐛 A heavy preview no longer fills the GPU's memory until Coollab crashes while its window is minimized or hidden.
- 🐛 Picking a scene in an input that a hidden wire fed no longer fails with an internal error.
- 🐛 The Mix node is back in the nodes menu: an image-mixing effect of the same name hid it, and is removed.
- 🤏 A Brick, ISF or other library file that does not load now says why in a notification, and searching the nodes menu for it lists it greyed out, with the error on hover, instead of finding nothing. A file that loaded before still places its last working version, as its hover says.
- 🐛 A particle resting against a wall or in a pile reads its true speed, instead of a speed pushing it into the wall, so a size or a colour by speed is right there too. Piles of particles look a little different, and piles of boxes now stand in taller columns.
- 🟦 Bounce in Bounds' Bounciness also sets how far a particle bounces back in: at 0% it stops against the side instead of bouncing. A slow particle stops against a side rather than bouncing forever.
- 💥 A particle rule's constraint can no longer change the velocity: the step works it out from how far the constraints moved the particle, and a rule changes it in an `evolve`. In a project made earlier, update its Bounce in Bounds, Particle Collision, Constrain to an SDF and Wrap nodes from the library: until then Bounce in Bounds and Constrain to an SDF show an error, Particle Collision pushes particles apart twice as hard, and particles wrapped by Wrap fly off.
- 🐛 Translate's point works as Rotate's: a shape or an image wires into it instead of being refused, and while nothing is wired into it, it shows the image picker, a Checkerboard by default, instead of a value. Screen's `under` shows the image picker too, like its `over`.
- 🤏 A transition or a blend with nothing plugged into its two images shows two different ones, a Checkerboard and a Radial Gradient, so you see what it does, instead of the same Checkerboard twice; so does a scene you make from the Image transition or Image blend template, and inside it, its two image Inputs show them too, so the transition previews in the scene itself instead of on a transparent image. Any other image Input of a scene you make shows a Checkerboard instead of transparency, inside the scene and where the scene is placed with nothing plugged into it. In a project made with an earlier version, a transition or a blend says the project holds no Radial Gradient until it is placed again from the library.
- 💥 For Brick authors: the mix written for what a Brick computes is imported from `builtin::mix`, beside Coollab's other own modules, instead of `coollab::mix`. Bricks importing the old path keep working.
- 🟦 New node Over: lays an image on top of another, as layers stack, over opaque black until something is wired below.
- 🤏 An input taking colours along a number, such as Color Plot's, holds a Color Ramp until something is wired into it, as one taking a curve holds a Sine.
- 🤏 An ISF's image input holds a Checkerboard until something is wired into it, as a Brick's does (every image input, those an ISF reads as a texture included), instead of reading transparent: an unwired ISF effect now shows what it does. An ISF a project placed before, its image input left unwired, asks to be placed from the library again.
- ⚡ An ISF is read in the background instead of freezing the window while its code is parsed: a freshly placed copy shows its pins a moment later, and one whose file you edit keeps its pins meanwhile, still taking wires.
- ✨ Audio-reactive ISFs, those gathering texels (`textureGather`), and those passing an image to a function they define in several versions are composed like any other ISF instead of rendering an image at the preview's size. An audio-reactive one is read exactly where what reads it reads, at any resolution; what a gathering one reads is rendered at the preview's size first.
- 🐛 In an ISF with a vertex shader of its own, reads by `textureLod`, `texelFetch`, `textureOffset` or `textureProj` are no longer upside down, and such reads of an audio input read its samples as `IMG_NORM_PIXEL` does.
- 🐛 Colours along a number with alpha, such as a Color Ramp's, wire into a Brick's input taking colours without alpha, composited over black by default, instead of failing to compile - and such an input with nothing wired into it, which holds a Color Ramp, compiles too. A Color node wired into such an input no longer fails with an internal error.
- 🐛 Fractalize Colors shows its finer and finer copies instead of blocks, and a node whose Color Space you pick, such as Mix Colors, no longer renders garbage on a computer without a graphics card.
- 🐛 A Brick giving a single colour, such as Combine Color, plugs into an image Output node, filling the image.
- 🤏 A 3D shape can no longer be wired into a Brick that would turn it into a colour at each 3D point, such as the Laser Renderer, which nothing could show: the wire is refused, saying why.
- 🤏 The window reopens where it was last: on the same monitor, at the same position and size, maximized if it was.
- ✨ An image wired into a node's curve input, such as a colour picked for each number, is read at each pixel, whatever number the node asks it for.
- 🐛 A Brick whose file does not parse shows its error on its own node, instead of on the node wired into it.

### Contributors

- Jules Fouchy
- Talia'Kah
- javelfraise

## 2.0.0-alpha.2 Colors

### Highlights

- **Colours that mix well**: Mix Colors and Color Ramp mix in Oklab - no dull, darker middle - or in the colour space you pick.
- **New patterns**: Noise, Fractalize, Linear, Radial and Angular Gradient, Edges and a black and white Checkerboard, all greyscale, to colour with a Color Ramp or Combine Color.
- **See your curves**: Plot and Color Plot draw a Sine, Keyframes or a Color Ramp.
- **Scenes as functions**: wire a whole scene where a node reads a function.
- **Faster heavy graphs**: a Resolution setting per node and per scene, and a Bake switch.
- **A tidier nodes menu**: a Shapes tab, a few families, shorter descriptions, and sizes dragging on a logarithmic scale.
- **Breaking**: the third-party ISF shaders no longer ship, their licences being unclear: import the ones you used from https://editor.isf.video/shaders.

### All changes

- 🐛 On Linux, an image or shader linked from outside the project folder updates its nodes again when you edit it in another app.
- 🐛 On macOS, a project or library folder reached through a symbolic link picks up your edits to its files again.
- 🐛 The performance badges and the op profile no longer read zero for a preview with feedback or particles.
- 🐛 An ISF reading its image at a level of detail of its choosing (`textureLod`, a bias) reads it at full resolution, as in other ISF apps, instead of blurred.
- 💥 Bricks declare a colour's encoding with `space` - `"linear_srgb"`, `"srgb"`, `"oklab"` or `"oklch"`, as the options of a `ColorSpace` input are spelled - replacing `transfer`: a Brick can read and write its colours in Oklab or OkLCh, converted from and into what is wired into it.
- 💥 A Brick calls `antialiased_step` by importing it, `import builtin::antialias::antialiased_step;`: the helpers Coollab writes its own shaders with are modules of the package `builtin`, which a Brick or a module may import.
- 💥 Colours mix with the new Mix Colors node, in Oklab - no dull, darker middle, and a colour fading toward transparent keeps its colour - and no longer with Mix. HDR colours wired into it are tonemapped first.
- 💥 A Brick's slots of a generic type `T` share one encoding, that of what is wired into the first of them, and declare none of their own; Bricks mix with `coollab::mix::mix_values`, written for what they compute, which replaces the `coollab::oklab` module: a Brick computing in Oklab declares `space: "oklab"` instead.
- 🟦 Mix Colors and Color Ramp get a Color Space input: they mix in Oklab by default, or in linear sRGB, sRGB or OkLCh, switched without recompiling.
- ✨ A Brick can let the user pick the colour space its code works in: a `ColorSpace` input, which its colours name with `space: {input: "space"}`.
- 🟦 Mix Colors is a transition, listed with the transitions and found by "crossfade", "dissolve" and "fade"; the Crossfade ISF, the same effect in sRGB only, leaves the library.
- 🤏 A search in the nodes menu opened by dragging a wire lists first the nodes taking it into their main input: dragging a colour and typing "mix" offers Mix Colors before Mix, which would read the colour as a number.
- ⚡ An ISF filter or a Brick reading an expensive function at many points (a blur of a heavy shape) computes it once into an image and reads that, when it is estimated cheaper and loses no detail.
- ✨ A node's Resolution, in the Inspector: what it computes renders at a fraction of the scene's resolution - 50% computes four times fewer pixels - and the nodes reading it read it upscaled. Trade a heavy node's sharpness for speed, or go above 100% to supersample.
- ✨ A scene's Resolution, in the Inspector with nothing selected: the whole scene renders at a fraction of its resolution, shown upscaled, each node's own Resolution multiplying it.
- ✨ A scene wired into a node reading a function takes as arguments the inputs that node names: Mix Colors wired where a function of `t` is read becomes the gradient from its two colours, its `t` the argument. Its other inputs keep their values and wires.
- ✨ A graph scene can be wired where a function is read, its Input the argument, when what it computes from it is computed at each point (a Sine eased by a Smoothstep).
- 🟦 New Plot and Color Plot nodes, to see a curve or a gradient: wire a Sine, a Keyframes or a Color Ramp into them.
- 💥 A node's preview shows its value, never its curve: a Sine alone shows a grey. Wire it into a Plot to see its curve.
- 🤏 Which inputs of a scene take the arguments of a node reading it as a function no longer depends on their names: the input playing the argument's role, else the one whose type fits best, its main input first among equals. A graph scene can take several arguments.
- ✨ A Table column's role is chosen in the Table tab among those its type can play, and guessed from its name only when its type can play it; a CSV header `pos` plays the position.
- 🟦 Filter matches its predicate's inputs to the Table's columns by role, then by type, never by name. Two columns of one type with no role, read by fewer inputs than them, are refused until you give them roles.
- 💥 A Table wired into an input taking one value is refused, with the fix to wire a single value into it, instead of computing the node once per row.
- 🟦 Screen's `under` shows a colour picker while nothing is wired into it, transparent until set, instead of a checkerboard.
- 🟦 A Plot placed alone plots a Sine, the default curve of a node reading a function of a number.
- ✨ Bricks declare whether an unwired input shows a picker of the function it places or its value's widget, with `widget: "function"` or `"value"`; without it, an input an effect works on shows a picker when a function stands in for its type.
- 💥 The third-party ISF shaders (Cloud Vortex, Truchet, Game of Life, the audio ones, ...) and Date no longer ship with Coollab, their licences being unclear: import the ones you used from https://editor.isf.video/shaders into your own library. Coollab will ship its own versions of the best of them.
- ✨ A Shapes tab in the nodes menu, for Disk, Square, Outline and Soft Shape. Rotate and Translate are listed there and with the images alike.
- 🤏 Shapes are green, as in Coollab 1, and a greyscale image is grey like the numbers driving it, blue staying for colours. Rotate and Translate take the colour of what they deform.
- 🤏 The nodes menu groups its images into a few families - Patterns, Noise, Gradients, Color, Transform, Blur, Stylize, Feedback - in that order, instead of one per author's whim. Color Ramp is listed with the image modifiers.
- 🤏 The shipped nodes' descriptions are shorter, saying only what their name and inputs don't, and an input whose meaning isn't obvious explains itself in its tooltip.
- 🤏 Sizes, radii and frequencies (Disk, Square, Outline, Checkerboard, Sine, Drag, Init Size, Boids, ...) drag on a logarithmic scale: as fine near 0 as far from it.
- 💥 A number shown as a colour is the grey of that perceptual lightness (Oklab's), and a colour read as a number gives its lightness, replacing luminance: 0.5 is a grey that looks halfway between black and white, and a grey read back gives the number it came from.
- 💥 Checkerboard is black and white, to colour with a Color Ramp, and its size drags on a logarithmic scale. Its colour and the transparent squares are gone.
- 💥 Color Gradient is renamed Color Ramp; the node that draws a colour gradient to look at it is now Color Plot.
- 🟦 New Linear Gradient, Radial Gradient and Angular Gradient nodes, greyscale, replacing the Gradient ISF.
- 🟦 New Noise node: a smooth greyscale value noise, of a size and a seed.
- 🟦 New Fractalize and Fractalize Colors nodes: finer and finer copies of a noise or any pattern averaged together, for clouds, rock and detail.
- 🟦 New Combine Color node: a colour from a lightness, a chroma and a hue, each a number or an image - a noise for the lightness and another for the hue gives what one Color Ramp can't.
- 🟦 New Edges node: opaque where an image changes fast, along its edges.
- 🤏 A greyscale image input left unwired (Edges, Fractalize) shows a Checkerboard, as a colour one does, instead of nothing.
- 🟦 New Mask node: keeps a colour image where a greyscale mask is opaque. Edges of an image as its mask colour its edges.
- 🐛 A colour image with transparency wired into a greyscale input (Edges, Fractalize) is read as its lightness over black, instead of being refused.
- 💥 A particle rule's neighbour radius is declared a `Length`, no longer a `Number`. The shipped rules' radii, softnesses, sizes and reach are lengths too, in the same unit as before.
- ✨ A node's Bake switch, under Advanced in the Inspector: whether the nodes reading it read it from an image computed once per pixel, or compute it at each read. Auto decides by an estimate of the cost, and says why beside the switch; Always and Never override it where the estimate is wrong.

### Contributors

- Jules Fouchy
- javelfraise

## 2.0.0-alpha.1

### Highlights

The first alpha of Coollab 2: a new engine and a new editor, rebuilt from scratch to go beyond what Coollab 1 could do. It's early, so expect few nodes and rough edges - here is what you can already do:

- **A node editor**: find nodes in a searchable menu, by name, keyword or category, wire them together, and see the result live in the preview.
- **About 50 effects to play with**: generators, feedback trails, glitches, blurs, fluids and reaction-diffusion... All of them are ISF shaders, the open format of VDMX and other VJ tools.
- **Shapes that flow from node to node**, as in Coollab 1: a Disk wired into an Outline is drawn as one image, and moving a slider never recompiles. Pick the shape an Outline draws, or the image an effect reads, from a list showing each node's thumbnail, and edit its settings right below it - and write such nodes yourself, in a few lines of WGSL.
- **Curves and gradients**: shape a curve by hand with Keyframes, or colours along a line with Color Gradient, editing their keys right on the curve, and drive any value with them.
- **Scenes and transitions**: switch between several setups, with a crossfade between them.
- **Your own images and shaders**: drop images and ISF shaders on the canvas; they are copied into the project, which keeps working wherever you take it. Edit one in another app and the nodes using it update live.
- **Work on a project together**: put the project folder in a shared Google Drive, Dropbox or OneDrive folder, and everyone's changes show in the others' Coollab within a minute.
- **Fluid editing**: undo and redo your edits, find any action in the command palette, use keyboard shortcuts, drag numbers as in Blender, and keep working while Coollab recompiles your graph in the background - the interface doesn't freeze - and animations and feedback trails keep running through your edits. A light theme too, for those who prefer it.
- **Shortcuts and gestures** (Ctrl is Cmd on macOS):
  - **Keyboard**: `A` add a node at the mouse, `Ctrl+Z` undo, `Ctrl+Y` or `Ctrl+Shift+Z` redo, `Ctrl+Shift+P` command palette, `Ctrl+E` export an image, `Delete`/`Backspace` delete the selection, `Ctrl+C` / `Ctrl+X` / `Ctrl+V` copy, cut and paste it (even into another project), `Ctrl+D` duplicate it, arrow keys nudge the selected nodes.
  - **Navigate**: drag with the middle or right button to pan, the wheel (or `Ctrl` + wheel, or a pinch) to zoom around the mouse, `Shift` + wheel and `Alt` + wheel to pan sideways and up and down; dragging anything to the edge of the canvas scrolls it.
  - **Select**: click a node or a wire, `Ctrl` + click to add it to or remove it from the selection, drag on empty space for a box selection (`Shift` to add to the current one), click empty space to deselect.
  - **Move**: drag a node to move it with the rest of the selection; nodes snap into line with their neighbours and make wires straight (hold `Shift` not to snap).
  - **Wire**: drag from one pin to another; drop a wire on empty space to pick the node it should lead to; drag from a wired input to rewire it; right-click a wire, or select it and press `Delete`, to remove it.
  - **Cut**: `Ctrl` + drag a stroke across wires and nodes to remove them all; like `Delete`, removing a node keeps the chain connected around it.
  - **Insert into a wire**: double-click a wire, or click the `+` that appears when hovering it, to insert a node there; or drop a node onto a wire to put it there (hold `Alt` to move past wires); the neighbouring nodes slide aside to make room.
  - **Add**: right-click empty space, or press `A`, to place a node there.
- **Several scenes per project**, and scenes to share as files.
- **Your own scenes**: give a scene Inputs and Outputs, then place it in another scene like any effect.
- **Tables**: make one or import a CSV, edit it together, and work on it with nodes - sort, filter, keep the first rows, join two, or run any node once per row.
- **Particles**: build particle effects from ready-made rules from the library - sprays, gravity, drag, attractors, vortices, flocks, bouncing or wrapping in a box, colliding into piles, colours and sizes changing over a particle's life - or write your own.
- **Your work is always saved**: every change is written as you make it, and your project reopens where you left it.
- **Export images** of your creations.
- **Tell us what goes wrong**: the Feedback button in the menu bar sends us an idea or a complaint, a bug of ours offers to send its report in one click, and after a crash Coollab offers to send what happened - nothing leaves your computer unless you press Send.
- **A first step towards accessibility**: menus and panels work with screen readers (the node canvas doesn't yet).
- **Scriptable**: tools and AI agents can drive Coollab (over HTTP and MCP).
- **Ready to install** on Windows, macOS and Linux.

### All changes

- ✨ Any node can run at its own update rate, Bricks and nodes taking a shape or an image included
- ✨ A graph of your own can give a shape or a curve, not only an image: wire it into a node wanting one, as you would a Brick
- ✨ A shape or a Brick wired into an ISF is read exactly where the shader reads it, at any resolution, instead of first being rendered at the preview's size
- 🐛 An ISF reading its image at a coarser level (an LOD bias, `textureLod`) now blurs it, as it was written to
- ✨ An ISF can be wired into anything reading an image, which reads it exactly at every point, past its own frame too - effects and multi-pass ISFs included, with no intermediate image between an effect and what reads it
- ✨ An ISF whose own functions take an image to read (`blur(inputImage, uv)`) reads what is wired into it exactly too
- 🐛 An ISF's buffers, its feedback trails included, are stored in 8 bits unless it asks for `FLOAT`, as in VDMX and the other ISF hosts, so feedback effects look as their authors made them
- ✨ An input taking a shape, an image or a function (Outline's shape, Filter's condition) takes any node wired into it, or one picked from a searchable list showing each node's thumbnail
- ✨ The inputs of the node picked for an input are edited right below it in the Inspector, nested as deep as needed, and a pick can be expanded into a node of its own on the canvas, or a node collapsed back into the input it feeds
- 🟦 Particle Rules pick the shape or the image they read like any node does
- 🟦 Sprites draw each particle by default as a Soft Shape of its particle shape, a disk or a square, whose softness and alignment you can now edit
- 💥 3D is Z up, so a 2D scene placed in 3D lies on the ground as a map seen from above; models are turned and scaled into meters when they load
- ✨ A Brick can give a field two values, one for 2D and one for 3D (`{"2d": .., "3d": ..}`): a default, a label, a range...; the shipped particle rules point "up" along each dimension's up
- 🤏 A number wired into a length says what 1 means: half the image's height in 2D, a meter in 3D
- 💥 Bricks declare a colour's encoding with `transfer` (`"Srgb"` or `"Linear"`) and a direction's coordinate frame with `frame` (`"World"`, `"Tangent"`), replacing the `space` key
- 🟦 Keyframes: a curve you shape by hand, from keys you add, drag and delete, each segment constant, linear or a Bezier with free handles; before the first key and after the last it holds, repeats or goes back and forth
- 🟦 Color Gradient: colours placed along a line, blended smoothly (in Oklab, so there's no dark band between two colours nor toward transparent), each segment constant or linear
- 🟦 Mix: blends between two values of any kind - numbers, angles (the short way round), colours, positions, directions
- 🟦 Size over Life, Opacity over Life and Color over Life follow a curve or a gradient of your choice over a particle's life, a Keyframes or a Color Gradient by default, instead of going from a start to an end value
- ✨ The Inspector edits the keys of a Keyframes over its curve, and those of a Color Gradient over its ramp, both drawn exactly as they render; editing a key never recompiles
- ✨ A node giving a curve (a Sine, a Smoothstep, a Keyframes) is previewed as its plot, and one giving a colour along a line as its ramp
- 🟦 Attractor to an SDF and Constrain to an SDF, in the library: particles pulled towards the edge of any shape you wire in, or kept inside it - or out of it, as an obstacle
- ✨ A shape or an image wired into a particle rule is read exactly as it is, instead of first being rendered at the preview's size, and a simulation behaves the same at every export resolution; a node using derivatives is still rendered first, at a fixed size
- 🤏 A particle rule's shape or image input left unwired reads a Disk or a Checkerboard, so a rule placed alone already does something
- 🤏 A particle scene can hold more than 4 million particles
- 🐛 A shape a node of yours reads inside a condition (`if`) has clean edges, where they could be broken; the edge's width no longer comes from screen derivatives
- 💥 Particle rules are Bricks (`.clbbrick`): each function of a rule is an output playing a simulation role (`force`, `init`, `constraint`...), reading and writing a particle's parts by role (`{role: "velocity"}`) instead of through structs, and drawing random numbers from the `rng` it is passed; rules import modules like any Brick
- ✨ A force rule placed in an ordinary graph is the vector field it is: Gravity or a Vortex wired into a node reading a displacement
- ✨ Modules: put WGSL code shared by several of your nodes in a `.wgsl` file of your library's `Modules/` folder, and import it from them (`import user::shapes::square;`)
- ⚡ Editing a module recompiles only the shaders that import it, and reloads only the nodes that import it; a node that failed for lack of a module loads as soon as you add it
- 💥 An entry of your library no longer hides the one Coollab ships under the same name: both are listed, yours marked "(yours)"
- ✨ When something a node runs has a newer version, its Update menu updates all the nodes running it or only this one
- ✨ Edit a file of the library while your project is open and the nodes using it update at once (not an undoable step: edit the file again); a change found when you open a project is offered on each node, never applied by itself. The Follow checkboxes and "Always auto update" are gone
- ✨ A file of yours placed in a project (an image, an ISF, a node) takes your edits to it by itself
- ✨ A library entry keeps working in your projects when you rename or move its file, once it declares an `id` (in its `.clbbrick`, or in a `.clbmeta` file beside it); a `name` sets the name the menus show
- 💥 A node names another node it uses with its package: `default: "coollab::Disk"` for one Coollab ships, `user::...` for one of your library; a module is in your library's `Modules/` folder (`Modules/shapes.wgsl` is `user::shapes`)
- 🤏 The library Coollab ships is sorted by format: `Bricks/`, `ISF/`, `Particles/`, `Images/` and `Modules/`
- 🟦 Disk: a disk, as a shape you can pass on to other nodes, or see drawn white on transparent
- 🟦 Outline: the outline of a shape, of the thickness you choose; with nothing wired in, it outlines a disk
- 🟦 Invert Color: turns an image into its negative, keeping its transparency; with nothing wired in, it inverts a checkerboard
- 🟦 Checkerboard: squares alternating with transparent ones
- 🟦 Sine: a wave swinging between minus and plus its amplitude; wire the time into it to make anything oscillate, or wire it into a node wanting a curve, as the curve itself
- 🟦 Smoothstep: an easing from 0 to 1, smooth at both ends
- 🟦 Screen: blends one image over another, lightening it
- 🟦 Rotate: turns a shape or an image around the middle of the image
- ✨ Wire a shape, an image or a varying number into a node wanting a single value, and it is applied at every point: a noise into a Disk's radius gives a wobbly disk, a shape into Rotate turns it, two images into Screen blend them pixel by pixel
- ✨ A modifier with nothing wired into it works on a default you can change from a dropdown: Outline outlines a disk, Invert Color and Rotate a checkerboard
- ✨ A number plugs into a length: Sine drives a Disk's radius
- 🤏 Percentages (an opacity, a mix, a fader) are shown in percent, and no longer stop at 100%: 120% is allowed, past the slider's end
- ✨ A percentage plugged into a number input is rescaled onto that input's range, a range you can edit on the wire; a number plugged into a percentage is kept as it is, with clamp, wrap and remap on the wire to choose from
- 🐛 Copy, paste and duplicate keep the conversion chosen on each wire
- ⚡ Editing a particle rule's file no longer freezes the editor while its code is checked: its nodes keep their pins meanwhile, and the preview waits for it
- 🤏 A particle rule that fails says why on its node at once, and in the Errors window, without waiting for its particle scene to compile
- 🐛 Undoing an update of a particle rule brings back the particle toggles the update changed, and a toggle you change while the rule is being checked stays as you set it
- 🐛 Clean up no longer removes a scene a node still places
- ✨ Write your own nodes as `.clbbrick` files in your library folder: a few lines of WGSL computing a shape, a pattern or a colour, with inputs that show as sliders or pins
- 🤏 A pin's shape says what flows through it: a circle for a single value, a square for an image, a diamond for any other function, a stack for a list or a Table
- 💥 A particle rule declares an image input as a function of a position (`parameters: [{id: "position", type: "Position2D"}]`), and a Table column feeds an input playing a role only when it plays that role too: a CSV column named like a role (`position`) is given it when imported
- 🐛 Particles show the colour you picked instead of a lighter one, and Init Color Between Two and Color over Life blend their colours in linear light, without a muddy middle
- ✨ A Table's colour column colours the particles it spawns or seeds, as it is, without retyping it as a vector
- ✨ A particle rule's inputs can be angles, durations and frequencies, and a rule declares beside each value it reads whether it reads colours in linear light or in sRGB, and angles in radians, degrees or turns
- 🤏 Undo and Redo with nothing left to undo or redo, and Delete and Duplicate with nothing selected, quietly do nothing instead of popping up a message
- ✨ Import Image File in the nodes menu: pick image files (PNG, JPEG, EXR, ...) and a node for each lands where you opened the menu - wired in, when you opened it by dropping a wire
- 🟦 Particle Collision keeps particles from passing through each other: they pile up like balls, or like crates in a scene of the Square shape
- 🟦 A particle's size replaces its radius: the sides of the box it fits in, so particles can be ellipses and rectangles. Init Size gives the size each is born with, as a Table's `size` column does, and Size over Life grows or shrinks it over their life, a multiplier from 1 to 0 by default
- ✨ A particle scene's particles are disks or squares - its Shape, in the Inspector when no node is selected - which Sprites draws by default wherever the particles go, a graph receiving them included, an ellipse or a rectangle of each particle's size, nearly crisp, with a thin soft rim inside its edge; wire any image into Sprites' Sprite to draw it on each particle instead, stretched over its size: a Square, a Checkerboard, a Disk into a Soft Shape to choose how soft it is
- ✨ A new nodes menu: search nodes by name, keyword or category, or browse tabs by what they work on (Images, Text, Math, Events, Tables, Particles, Inputs & Outputs), images sorted into generators, modifiers, renderers, transitions and blends, then by category, particle rules by what they drive. Your project's own scenes sit beside the library's. Dropping a wire shows only the nodes it can connect to, and a search still lists the others, greyed out, with why on hover
- 🤏 A scene's name, categories, keywords and description are edited in the Inspector when no node is selected; its categories decide where the nodes menu lists it
- 🐛 A node dropped onto a wire goes in by the pins that take the wire, and not at all when none does
- ✨ Numbers are dragged like in Blender: drag sideways to change the value from where it was - the cursor hides, never stops at the screen's edge, and comes back where you pressed - and move up or down while dragging to go faster or slower, a ladder showing the speed; a drag stays inside the value's range; click to type a value, or a math expression like `46/3` or `pi*2`. A bar shows where the value sits in its range, starting from the value where the node does nothing
- ✨ A Value or an Input can say how its number is dragged: its range (either end may be left open), a logarithmic scale for values spanning several magnitudes (a zoom, a frequency), its drag speed, a step ("odd numbers" is a step of 2 from 1) and how many decimals to show
- 🤏 A value outside what an input accepts is brought back into it, whether typed, set by a script, or left behind by an update of the node
- 🤏 A particle rule whose input's default lies outside the values it accepts doesn't load, and says which input to fix
- 🐛 Cut, Copy and Paste in the Edit menu work, as their shortcuts do
- 🐛 Clicking a node's title selects the node, and right-clicking anywhere on a node opens its menu
- 🐛 Delete and Backspace remove the selected nodes wherever the mouse is - before, only over empty canvas - unless you are typing in a text field
- 🐛 Undoing the deletion of a node selects that node alone, not the nodes it was wired to
- 🐛 Ctrl+Shift+Z redoes, instead of undoing
- 🤏 Nodes and pins are coloured by what they carry - images, text, numbers, events, tables, particles - in colours told apart with every kind of colour blindness, and a number's pin shows its dimension with one, two or three dots
- 🤏 A scene's inputs, outputs and values are compact pills, pointed the way they cross the scene's edge, and the nodes menu shows them as they look
- 🤏 A particle rule shows an icon per attribute it drives, a click turning it on or off, and an eye to leave it out of the system, on the canvas and in the Inspector
- 🤏 With Performance on, a node's cost shows above it, so the node never grows
- ✨ A light theme, from the command palette ("Switch between the dark and the light theme")
- 🤏 A true/false wired into a number reads as 1 or 0, and into a colour as white or black; a number wired into a true/false is true above a threshold you set on the wire (0.5 by default, 0 for a value from -1 to 1); a Table's number column turned into true/false follows the same rule
- 🤏 Your library folder takes files anywhere in it, at its top or in folders of your own. A `.clbmeta` file beside any of them (`blur.fs.clbmeta`) gives it categories, keywords and a description; an ISF's own categories and description count too
- ✨ A new scene starts from what it will be: an image generator, modifier, transition or blend, with its main inputs and output already there, and kept there so the scene stays what it is. A new project starts with an image generator
- ✨ A particle rule can be filtered, in the Inspector: it runs only on the particles of the spawners you tick, and only while a condition you write on their attributes and their Table's columns holds (`age > 2.0 && position.y < 0.0`) - two Init Color rules colour two sprays apart, Gravity pulls one spray only. Deleting a spawner unticks it everywhere
- 🤏 A rule whose file changes so that it spawns particles loses its filter - a spawner has no particle to test yet - and a notice says so, in the same undo step
- ✨ A particle scene draws with as many renderers as you place, all into its one image; each can be filtered like a rule, to draw only some of the particles - soft sprites on one side, crisp ones on the other
- ✨ A particle scene can be placed in another of the same dimension, as a pack: its rules, spawners and Tables of particles join the other's, each placement making particles of its own, which its rules and renderers act on alone - or with no spawner of its own, a pack of rules, every particle of the outer scene - and its Inputs are the node's pins. It behaves like one rule - a toggle per attribute its rules drive, an eye to leave it out, a filter applying to all its rules and the renderers it brings - and counts as one spawner in the other rules' filters; "Include Renderers" brings its renderers along, and with none placed in either, the outer scene draws with its default sprites
- ✨ A particle scene is an image generator wherever it is placed, its image its first pin, listed with the image generators; inside another particle scene, placed from the Particles tab instead, it is a pack, and the Inspector switches a placed one between the two. Outside a particle scene, the nodes menu's Particles tab says particle rules go in a particle scene, and creates one
- ✨ Two nodes in the Events tab: Every fires an event every given time, and Flip Flop alternates between two events, A then B, each time an event fires it - with a Trigger button to fire it by hand
- 🤏 A particle scene placed in a graph scene shows on its node an icon for each attribute of its particles its rules drive - their position, their colour... - dimmed, since they are set inside the scene
- 🤏 A renderer in a particle scene can draw a Table wired into it instead of the scene's particles, which the scene then draws with its default sprites
- 🤏 A particle scene is transparent where there are no particles, so placed over another layer it shows that layer between them
- 🐛 An ISF shader passing an element of an array, a struct field or a vector component to a function's `out` or `inout` parameter no longer crashes Coollab on Vulkan
- 🐛 A particle rule passing a pointer into part of a variable (`&values[0]`, `&s.field`) to a function shows an error instead of crashing Coollab on Vulkan
- 🐛 A particle scene spawning from a Table with no row - an empty CSV, a filter keeping nothing - or whose particles such a Table gives, has no particle instead of failing
- ✨ Particles can read their neighbours: a rule asks for those within a radius and sums what it takes of each, and Boids, a new rule, flocks the particles like birds or fish
- 🤏 An image input you leave unwired reads transparent rather than black, so an effect placed with nothing wired in shows only what it draws itself
- ⚡ Editing a graph no longer freezes Coollab while its shaders compile: they are built in the background, and the preview keeps showing the last frame until the new graph is ready
- ⚡ A scene the switcher is not showing, and anything in a graph that nothing reads, no longer costs work every frame
- ⚡ Editing a graph reuses the shaders it already built instead of compiling them again, and the intermediate images of a frame share their memory
- ⚡ An image in your project is read and decoded once, however many graphs use it and however often you edit them, and again only when its file changes
- ⚡ What Coollab keeps in memory to go faster stays within what your GPU and your computer can hold, letting go of what was used the longest ago, instead of running the graphics card out of memory on big scenes
- ⚡ An ISF used several times is compiled once, and stays compiled while you edit the rest of the graph
- ⚡ Opening a project, or adding effects, shows the preview sooner: the effects a graph uses, and the passes of a multi-pass effect, compile in parallel
- ⚡ Animated effects render much faster and take less graphics memory: a multi-pass ISF up to four times faster, with about a quarter less memory
- ⚡ A still graph showing an image of another size than the render no longer resizes it again every frame
- ⚡ What Coollab keeps in memory to go faster lets go of what you haven't used for a few seconds, instead of growing until your graphics card is full
- ⚡ Pasting or duplicating many nodes is fast: it used to slow down with every node pasted
- ⚡ What doesn't move in your graph costs next to nothing each frame: a still 3D model or effect is up to 10 times cheaper to keep showing
- ⚡ A still graph using an image, or a switcher driven by another node, no longer redraws in the preview every frame
- ⚡ A scene's state delayed by a number computed by another node no longer recomputes every frame while the delayed image stays the same
- ⚡ A big image left in place rather than copied into the project is no longer read again at every edit of the graph, and when its file changes it shows at once, without recompiling the graph
- 🐛 The same ISF placed twice in a graph works: each copy keeps its own feedback trail, and one reading the time no longer fails to compile
- ✨ Editing the graph no longer resets the feedback trails and persistent buffers of the nodes your edit left in place: they keep running through your changes, even when you rename or move the nodes around them
- ✨ "Restart the preview" command (in the command palette): empties every feedback trail and restarts the time, without recompiling
- 💥 Projects saved by an earlier alpha lose the ISF shaders and images imported into them: import them again (the project's own scenes keep working)
- ✨ Particle scenes: a new kind of scene (pick it from the scene tabs' `+`), where particle rules from your library move the rows of a Table - one particle each, through "Particles from Table" - drawn as sprites; place the scene in a node graph like any other
- ✨ Particle rules that conflict are sorted out for you: the most recent change wins - placing a rule, turning one of its "Drive" toggles back on, enabling it - and a notice says what it turned off; one undo brings everything back
- ✨ Rules and "Particles from Table" can be disabled (in the Inspector, or the node's menu): a disabled one is left out of its particles, kept with its wires
- ✨ A rule setting what a column of the particles' Table holds - their position, their colour - writes over it, and "Particles from Table" says which of its columns are overridden, and by which rule
- 🤏 Hovering a particle rule in the node menu shows its documentation, what placing it would turn off, and which Table column it would override
- 🤏 A particle scene's "Minimum Rate" says the rate its particles actually step at, and whether its rules ask for more
- 🤏 Particle scenes tell you when nothing sets where particles start, and when particles never die and keep piling up
- 🤏 A particle scene shows its particles as soon as a rule makes some: they are drawn as sprites unless you place a renderer of your own
- 🤏 A particle scene whose minimum rate asks for more steps than a frame can run warns that its particles lose accuracy, on the node placing it
- 🟦 Particle rules in the library, to place in a particle scene - Spray and Spawn at Rate; Init Position (at a point, in a disk, in a box), Init Velocity (in a cone, at random), Init Color (one colour, or between two), Init Lifetime, Init Size, Init Opacity and Never Die; Gravity, Drag, Attractor and Vortex; Wrap and Bounce in Bounds; Color, Opacity and Size over Life; Kill outside Bounds - each documented when you hover it
- 🟦 Spawn Burst on Event, in the library: creates a number of particles at once, at one point, each time an event fires - another particle system finishing, say - once per frame however many steps its particles take
- 🟦 Spawn from Table, in a particle scene's node menu: creates a particle per row of the Table wired into it at each frame, each column playing a role (a position, a colour) its particle's starting value, which a rule setting that attribute writes over - the node says which of its columns are overridden; the Table's other columns of numbers and of 2- or 4-component vectors come out with the particles, unless named like a role or a shader function (`age`, `length`) - each particle keeps its own row's values, from every Spawn from Table, even as the Table changes - and the node says which columns it leaves out and why
- ✨ A particle scene placed in a node graph also gives its deaths: the particles that died during the frame, as they died, a Table like its particles'
- 🟦 Image pixels, in the library's Table tab: the Table of an image's pixels, each one's position and colour, keeping those more opaque or brighter than a threshold, or all of them, every pixel or one every few - wire it into Particles from Table to make particles of an image
- 🟦 Color from Image and Push by Image, in the library: colour each particle as an image is where it stands, or push it toward the image's brighter parts
- ✨ Particle rules can read images: an image input is read at any point in rule code (`image(position)`, the image's height spanning the particles' space from -1 to 1), and a colour's brightness read with `luminance(rgb)`
- ⚡ Particle pools grow at once to hold the rows of the Tables they spawn from, instead of a frame or two later - except for a Table whose row count only the GPU knows, another particle system's deaths: those rows wait for the pool to grow, and the ones it has no room for meanwhile are not spawned, which the scene warns of
- ✨ An Event input left unwired, like Spawn Burst on Event's Burst, has a Trigger button in the Inspector, which fires it once in the preview
- 🟦 Soft Shape makes any shape a mask, opaque inside and fading across its edge, from a fade half the image tall to about a pixel, centred on the edge, inside or outside it; Square draws a square; Outline outlines a shape centred on its edge, inside or outside it
- ✨ An opacity wired into a colour is white at that opacity, so a soft shape stays a mask over what is behind it, never an opaque grey; a number or a percentage wires into an opacity as it is
- ✨ A function wired into a function input of another type is converted value by value, like a single value would be: a Keyframes into Opacity over Life
- ✨ Particle rules can draw random numbers (`random(rng)`, a point in a disk or a box, a direction, a direction in a cone, a rate rounded at random): the same project draws the same particles every time, and each copy of a particle scene its own
- 🐛 A particle scene whose rules read one of its inputs renders when placed in a node graph, instead of failing with an internal error - as does any scene stepping at a rate of its own, or showing what its step just wrote, given what the scene placing it computes from its own inputs
- 🐛 An error a placed scene runs into before it renders - a minimum rate below 0, say - names that scene, not what reads its image
- 🤏 Sprites placed in a node graph, where it has no particles to draw, says to place it in a particle scene instead (the scene bar's + > Particles)
- ✨ Particles created by a spray die once their lifetime is over, 5 seconds unless a rule says otherwise; Never Die keeps them forever, and the over-life rules read how far into its life each particle is
- 🤏 An input a rule does not use, because what it drives is turned off, is greyed out
- 🤏 An error or a warning while rendering points at the node it comes from, as one while compiling does: a badge on the node, and "Show me where"
- ✨ Several scenes in one project: tabs above the node graph to add, rename (double-click) and delete scenes, each keeping its own view
- ✨ Your own node files: drop ISF shaders in `Documents/Coollab/Library`, and they appear in the node menu with ours (one with the same name as one of ours replaces it)
- ✨ A project keeps the nodes it uses: it keeps working when their files are moved or deleted, and a changed node file shows an "Update" button on its nodes rather than changing your project behind your back
- ✨ Export a scene to a `.coollab-scene` file, and import it into any project (File menu)
- ✨ Copy, cut and paste nodes (`Ctrl+C`, `Ctrl+X`, `Ctrl+V`, or the Edit menu), with the wires between them - into another scene, another project, or another Coollab. `Ctrl+D` duplicates the selection below itself, still fed by the same nodes
- ✨ Bring your own images and ISF shaders into a project: File > Import files... or Import a folder... (its folders are kept), or drop them on the canvas, where they are placed. A file bigger than 50 MB asks whether to move it into the project, copy it, or leave it where it is - and the 50 is yours to change there. The same image imported twice is stored once
- ✨ A Project tab lists what you imported, filed under its folders, and the scenes you made: drag one onto the canvas to place it. The node menu has a Project tab too, next to the Library
- ✨ Images in your library folder are nodes too, like ISF shaders
- ✨ An image or an ISF whose file changed shows an Update button, as library nodes do; right-click a node, or tick "Follow" in the Project tab, to take every new version at once - paint in your image editor and see it live, without each save becoming an undo step
- ✨ A file gone missing is shown once, on all the nodes using it, and in the Project tab: Locate... it, and the others missing from the same folder come back with it
- ✨ File > Clean up the project... removes what nothing uses - files you imported, scenes you made, library nodes - and moves their files to the recycle bin
- 🤏 An ISF's images and vertex shader are copied into the project with it, so it keeps working when the library's files move
- 🤏 Copied nodes and exported scenes bring the images they use, into another project or on another computer
- ✨ Share a project through a synced folder (Google Drive, Dropbox, OneDrive): what your teammates change shows while you work, and undo only ever takes back your own changes
- ✨ The menu bar shows who else has the project open
- ✨ When you and a teammate changed the same thing at the same time, Coollab shows both versions and lets you pick, instead of silently keeping one
- ✨ A linked file a teammate can't find on their computer is copied into the project by whoever linked it, or by anyone who has it with "Copy in" in the Project tab
- 🤏 A project saved by a newer Coollab is refused with the version it needs, instead of being misread
- ✨ Projects are saved as you work, every change the moment you make it, and the project you had open reopens at the next launch. File > New project, Open project..., Open recent and Save project as... (a new project is named after when you started it, lives in Coollab's own folder until you save it somewhere, and leaves nothing behind if you never change it)
- ✨ A change cut short by a crash is the only one lost, and Coollab says so when the project reopens
- 🤏 Undo and redo select the nodes they changed
- 🤏 Tools and AI agents can set the value of a node's parameters (`graph.set_pin_value` over HTTP and MCP), undoable like any edit
- ✨ Errors are shown where you can act on them: a toast for a failed action (stays until dismissed, with what to try), the compile error over the preview goes away with the edit that fixes it, and a broken node gets a badge - "Show me where" selects it and brings it into view. An "Errors" entry in the menu bar lists what is wrong now and everything reported this session
- ✨ A bug of ours says so, with a "please report this bug" block: one click sends the report, with what you add, this session's log and, if you agree, your project. A report that can't be sent can be saved as a .zip to send by email or on Discord
- ✨ Help menu - About Coollab, Report a bug, Send feedback, Show the log file - and a Feedback button always in the menu bar, to suggest a feature, say what you don't like or report a bug, with an optional email for a reply. A bug report carries the session's log and, unless you untick it, your project as it is - not the history of your edits, nor your user name or the names of who edited it. What a report holds and how long it is kept: coollab-art.com/Privacy
- ✨ After a crash, Coollab offers to send the crashed session's log at the next launch - nothing is sent unless you press Send
- ✨ A feature Coollab doesn't have yet says so, with "Ask for it" to tell us you want it
- ✨ A node file that loads with a warning (an ISF version Coollab doesn't know, read as ISF 2.0) says so in the Errors window, and a node folder that can't be watched too
- ✨ Emoji are drawn in colour everywhere in the interface
- ✨ An ISF shader that loads an image by an absolute path, which works only on the computer it was written on, says so
- ✨ After a hard crash, the log offered for the report now goes up to its very last line
- 🤏 Menu items that can't run right now are greyed out, saying why on hover, as in the command palette
- ✨ Coollab writes a log file per session (Windows: `%LOCALAPPDATA%\Coollab2\logs`), with the build, the machine, the GPU, every action and what the libraries it uses print - what a bug report needs. `log.read` and `log.reveal` for agents and the palette
- ✨ F shows the selected nodes, or the whole graph when nothing is selected, and Home always the whole graph, moving the canvas there smoothly
- 🐛 When the graphics driver resets (a driver update, a GPU crash), the preview comes back on its own instead of staying empty until your next edit
- 🐛 An ISF shader saved by an editor that adds a byte order mark at the start of the file loads instead of failing
- 🐛 A failed export, or a failed background job, no longer sits silently in the preview or disappears: it is reported where you are looking, and an export that found its file created meanwhile reopens the dialog to let you replace it
- ✨ Node editor: place nodes from the node menu (`A`, a right-click on empty space, or by dropping a wire on empty space), wire them, move, select, cut and delete them, with every gesture listed in the Highlights
- ✨ Live preview of the selected node, recompiled in the background whenever the graph changes, without freezing the interface; when a shader doesn't compile, the preview says why
- 🟦 Generators: Black Hole Sun, Cloud Eleven, Cloud Vortex, Cloudy Shapes, Color Diffusion Flow, Data Blocks, Date, Game of Life, Particle Zoom, Plasma Emitter, Space Is the Place, The Weave, Truchet, Turbulent Shapes, Weird Worms
- 🟦 Effects, to apply to a generator: 3D Rotate, Bloom, Edges, Feedback Mosh, Lidar, Long Exposure, Multi-Pass Gaussian Blur, RGB Display, Slit Scan, Soft Blur, Vertex Manipulator, Video Snake, Zooming Feedback
- 🟦 Switcher: several scenes in one node, switching between them with a Crossfade transition
- ✨ Undo / redo of every edit to the graph; a drag or a nudge with the arrow keys is a single step
- ✨ Command palette (`Ctrl+Shift+P`): every action of the editor, searchable, recently used first, with its shortcut; an action that can't run right now says why
- ✨ Image export (`Ctrl+E`): choose the file and the size, and export again with the same settings in one action; it warns before replacing a file (checked in the background, so a slow or network drive doesn't freeze the interface); the export runs in the background, with a progress bar and a cancel button, so even a large image doesn't freeze the interface
- ✨ Debug menu: the background tasks (sortable by any column, with cancel and pause), egui's inspection windows, and more
- ⚡ Coollab's window opens before the nodes are loaded: they load in the background, instead of delaying startup
- 🤏 A greyed-out button explains on hover why it can't be used
- 🤏 Placeholder text in text fields (like the export dialog's file name) is dimmed and in italics, so it no longer looks like text already typed in
- 🤏 A node placed from the library, or a file you import, is named without its file extension ("Blur", not "Blur.fs"), and gets a number when another one already has its name
- 🤏 Closing Coollab while an image is still being exported asks first instead of losing it - keep working, quit anyway, or quit once the export is done - and the window disappears at once even when settings are still being saved
- ✨ Screen readers: menus and panels describe themselves through AccessKit (the node canvas doesn't yet)
- ✨ Scripting: tools and AI agents can drive the editor over HTTP and MCP - run any command, take screenshots, read what's on screen and click it, and follow every command run and every background job with its progress as it happens
- ✨ Packages for every platform: a zip for Windows, a signed and notarized app for macOS (Apple Silicon and Intel in one download), and a Flatpak or a tarball for Linux
- ✨ App icon on every platform, in the taskbar, the Dock and the Linux app menus
- 🤏 If Coollab can't start, it says why in a message box instead of closing silently
- 🤏 When your project is too heavy for your computer and the preview stays slow, a quiet message names the nodes that cost the most, and one click shows on every node what it costs the frame - the "Performance" toggle above the graph
- 🤏 When Coollab's interface freezes, it says so and offers to send us what it was doing, so we can fix it
- 🐛 Coollab no longer says its interface froze when it was your computer slowing it down: in the background (its window covered, on a laptop on battery), or short of memory or busy with other apps - and when that pauses Coollab for more than a second, it tells you so
- ⚡ Coollab no longer runs flat out while its window is covered or minimized, which drained a laptop's battery: it slows down until you look at it again, and comes back on its own after the display it is on changes
- ✨ "Record a performance report", in the Help menu: reproduce what is slow, and send us what Coollab measured with a bug report
- 🐛 Editing a graph no longer sends its animated effects back to their start while their feedback trails go on: time keeps running through your edits
- 🐛 An effect declaring a variable named like a builtin (`TIME`, `DATE`), or naming one only in a comment, no longer gets that builtin fed for nothing
- 🐛 HDR images no longer show too dark
- 🤏 16-bit images keep their precision instead of being cut to 8 bits
- 🐛 Text edges are no longer darker than the text, and a coloured text shows its colour instead of a lighter one
- 🤏 Shrinking an image averages its light, so fine details and edges keep their brightness instead of darkening
- 🐛 An unlit material of a 3D model shows its colour instead of a washed-out one
- ✨ Tables: make one with "New table" (command palette or the Project tab), edit its cells, rows and columns in the new Table tab, and use its columns in your graph; editing a cell updates the preview without recompiling
- ✨ Import a CSV file as a table; "Edit its cells here" in the Table tab makes it editable
- ✨ Right-click a pin that groups several values (a table) to split it into one pin per value, and right-click again to fold it back
- ✨ Several people editing one table at the same time keep each other's changes, cell by cell, and editing a cell no longer recompiles the graph
- ✨ Export a table as a CSV file (Table tab)
- 🐛 Changing the type of a table's column converts its cells - a number becomes the first component of a vector - instead of leaving cells the new type can't read, which failed the preview
- 🤏 A CSV's `position x` / `position y` (or `color r` / `g` / `b` / `a`) columns are imported as one position or colour column
- ✨ Tables can hold true / false values, shown as checkboxes
- ✨ Wire a table into an input that takes one value, and the node runs once per row, giving a table back: the wire shows double
- 🟦 Table nodes: Keep the first rows, Sort (by a column, ascending or descending), Filter (keeps the rows a scene you pick says yes to), Add columns (joins two tables row by row). Sorting a big table never stalls a frame
- ✨ Wires convert what they carry: an integer plugs into a number input, and where a plug can be read several ways (round or floor, remap a 0-1 value onto a range, clamp or wrap into the input's range, drop alpha or composite it over a colour, tonemap or clamp a Radiance image, like an HDR photo, into a Color input) a badge near the input shows the wire's choice
- 🤏 An HDR image wired into an effect or shown in the preview is tonemapped by default, and colours brighter than white stay so between effects rendering in floats (a FLOAT or PERSISTENT pass)
- ✨ The Inspector: select a wire to change how it converts, or a node to edit its unwired values and the scenes it uses
- 🤏 Dragging a wire highlights only the inputs it can plug into
- ✨ Build your own scenes: add Input and Output nodes to a scene, then place it in any other scene of the project, where its inputs become pins you can wire or set
- 🟦 Value nodes (Number, Color...): a value local to a scene, changed in the Inspector without recompiling anything
- 🟦 Time Input, Date Input and Render Size Input: a scene reads the time, date or size of the scene placing it, or of the preview; when placed, these show as dimmed pins you can wire to override them
- ✨ Convert a Value into an Input of its scene, and back, from its right-click menu: its value and wires are kept
- ✨ The preview shows what your scene outputs (pick which Output when it has several); "Preview this node" in a node's right-click menu shows an intermediate result, "Preview the output" goes back
- ✨ A scene of yours with Number Inputs and a Bool Output can be the condition Filter keeps rows by
- 🐛 The images an ISF shader reads, and passes it hands to each other, are no longer converted to 16-bit floats on the way: they arrive as they are, at no cost
- 🐛 A 3D model's normal maps, and the colours of its smaller mip levels, are read as what they are: an opaque material's labels no longer turn black in the distance
- 🐛 A 3D model's environment image (a JPEG or a PNG) lights it with its real colours instead of washed-out ones
- 🤏 3D models are tonemapped with the same curve as everything else, the ACES tonemap a wire offers: they show darker than before
- 🐛 Two placements of one scene keep their own values: setting a value on one no longer changes the other
- 🤏 The Inspector edits vectors, colours and choice lists, not only numbers and checkboxes
- 🤏 Editing an Input's default never recompiles, and scenes already placed keep the values they were placed with
- 🤏 Resetting an input of a node placing a graph scene goes back to the default set on that scene's Input, not to zero
- 🤏 The colour picked in the Inspector is one undo step each time the picker is opened
- 🤏 An ISF input giving a MIN without a MAX, or the other way round, keeps it as one end of its range
- 🤏 A number wired into a colour gives an even grey ramp
- ✨ A "Values: Changes" debug window lists the values recently set, on which node, and by whom (the document, MIDI...)
- 🤏 Half-transparent pixels show in the preview over a checkerboard, so you see what is transparent
- 🤏 A glow, or particles overlapping, keeps its light in an exported PNG instead of being cut where it is brighter than it is opaque, and the preview shows exactly what the PNG will hold
- 🤏 When Coollab stalls for a moment (loading a big file, a busy computer), the preview's animations no longer jump ahead to catch up: their time slows down for that frame instead
- 🐛 A switcher can mix a 3D scene or an HDR image with ordinary images: the brighter-than-white ones are tonemapped as the preview shows them, instead of being refused
- 🤏 An effect keeps the precision of the image it is given: a 16-bit image stays smooth through a blur instead of banding, and parts brighter than white stay bright through it instead of being cut
- 🤏 A warning names the node where an image brighter than white gets cut to white when only its pixels could tell
- 🟦 Translate: moves a shape or an image, in 2D or in 3D
- ✨ Nodes written in WGSL, particle rules included, work in 2D and in 3D: a node follows the dimension of what is wired into it (of its particle system for a rule), and keeps the values you set when it switches back and forth
- ✨ Node authors share random draws through the `coollab::random` module (random directions, points in a disk, box or cone, a count that averages to any rate), the same in 2D and 3D
- 🟦 Image pixels takes a resolution: a shape or a pattern wired into it is drawn straight at that size, giving one row per pixel, instead of at the size of the preview
- ✨ A wire carrying a shape or a pattern into an image input shows, in the Inspector, the size it is drawn at ("Baked at"): the render size, or the size another input of that node receives, where it has one
- 🟦 An image read past its edge is transparent by default, so it composites over anything; the Image file node's Outside setting mirrors, repeats or stretches its edge instead
- 🐛 Push by Image reads the image correctly near the frame's edge, instead of the edge's colour stretched past it

### Contributors

- Jules Fouchy
- Akingram
- Guillaume Tritsch
- javelfraise
- Marex-coder
