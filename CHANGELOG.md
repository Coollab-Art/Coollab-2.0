# Changelog

Each version starts with its **Highlights**, a few lines for users on what changed for them, then **All changes**. A version's section is the description of its GitHub release.

- ✨ new feature
- 🟦 new node, or a change to a node
- 🤏 small improvement
- ⚡ performance
- 💥 breaking change (a project or a habit that needs adapting)
- 🐛 bug fix

## Unreleased

### Highlights

The first alpha of Coollab 2: a new engine and a new editor, rebuilt from scratch to go beyond what Coollab 1 could do. It's early, so expect few nodes and rough edges - here is what you can already do:

- **A node editor**: place nodes from a menu, wire them together, and see the result live in the preview.
- **28 effects to play with**: generators, feedback trails, glitches, blurs... All of them are ISF shaders, the open format of VDMX and other VJ tools.
- **Scenes and transitions**: switch between several setups, with a crossfade between them.
- **Your own images and shaders**: drop images and ISF shaders on the canvas; they are copied into the project, which keeps working wherever you take it.
- **Work on a project together**: put the project folder in a shared Google Drive, Dropbox or OneDrive folder, and everyone's changes show in the others' Coollab within a minute.
- **Fluid editing**: undo and redo your edits, find any action in the command palette, use keyboard shortcuts, and keep working while Coollab recompiles your graph in the background - the interface doesn't freeze - and animations and feedback trails keep running through your edits.
- **Shortcuts and gestures** (Ctrl is Cmd on macOS):
  - **Keyboard**: `A` add a node at the mouse, `Ctrl+Z` undo, `Ctrl+Y` or `Ctrl+Shift+Z` redo, `Ctrl+Shift+P` command palette, `Ctrl+E` export an image, `Delete`/`Backspace` delete the selection, `Ctrl+C` / `Ctrl+X` / `Ctrl+V` copy, cut and paste it (even into another project), `Ctrl+D` duplicate it, arrow keys nudge the selected nodes.
  - **Navigate**: drag with the middle or right button to pan, the wheel (or `Ctrl` + wheel, or a pinch) to zoom around the mouse, `Shift` + wheel and `Alt` + wheel to pan sideways and up and down; dragging anything to the edge of the canvas scrolls it.
  - **Select**: click a node or a wire, `Ctrl` + click to add it to or remove it from the selection, drag on empty space for a box selection (`Shift` to add to the current one), click empty space to deselect.
  - **Move**: drag a node to move it with the rest of the selection; nodes snap into line with their neighbours and make wires straight (hold `Shift` not to snap).
  - **Wire**: drag from one pin to another; drop a wire on empty space to pick the node it should lead to; drag from a wired input to rewire it; right-click a wire to remove it.
  - **Cut**: `Ctrl` + drag a stroke across wires and nodes to remove them all; like `Delete`, removing a node keeps the chain connected around it.
  - **Insert into a wire**: double-click a wire, or click the `+` that appears when hovering it, to insert a node there; or drop a node onto a wire to splice it in (hold `Alt` to move past wires); the neighbouring nodes slide aside to make room.
  - **Add**: right-click empty space, or press `A`, to place a node there.
- **Several scenes per project**, and scenes to share as files.
- **Tables**: make one or import a CSV, edit it together, and work on it with nodes - sort, filter, keep the first rows, join two, or run any node once per row.
- **Your work is always saved**: every change is written as you make it, and your project reopens where you left it.
- **Export images** of your creations.
- **A first step towards accessibility**: menus and panels work with screen readers (the node canvas doesn't yet).
- **Scriptable**: tools and AI agents can drive Coollab (over HTTP and MCP).
- **Ready to install** on Windows, macOS and Linux.

### All changes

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
- ✨ Several scenes in one project: tabs above the node graph to add, rename (double-click) and delete scenes, each keeping its own view
- ✨ Your own node files: drop ISF shaders in `Documents/Coollab/Library`, and they appear in the node menu with ours (one with the same name as one of ours replaces it)
- ✨ A project keeps the nodes it uses: it keeps working when their files are moved or deleted, and a changed node file shows an "Update" button on its nodes rather than changing your project behind your back
- ✨ Export a scene to a `.coollab-scene` file, and import it into any project (File menu)
- ✨ Copy, cut and paste nodes (`Ctrl+C`, `Ctrl+X`, `Ctrl+V`, or the Edit menu), with the wires between them - into another scene, another project, or another Coollab. `Ctrl+D` duplicates the selection below itself, still fed by the same nodes
- ✨ Bring your own images and ISF shaders into a project: File > Import files... or Import a folder... (its folders become tags), or drop them on the canvas, where they are placed. A file bigger than 50 MB asks whether to move it into the project, copy it, or leave it where it is - and the 50 is yours to change there. The same image imported twice is stored once
- ✨ A Project tab lists what you imported, filed under its tags, and the scenes you made: drag one onto the canvas to place it. The node menu has a Project tab too, next to the Library
- ✨ Images in your library folder are nodes too, like ISF shaders
- ✨ An image or an ISF whose file changed shows an Update button, as library nodes do; right-click a node's title, or tick "Follow" in the Project tab, to take every new version at once - paint in your image editor and see it live, without each save becoming an undo step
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
- ✨ Help menu - About Coollab, Report a bug, Send feedback, Show the log file - and a Feedback button always in the menu bar, to suggest a feature, say what you don't like or report a bug, with an optional email for a reply. What a report holds and how long it is kept: coollab-art.com/Privacy
- ✨ After a crash, Coollab offers to send the crashed session's log at the next launch - nothing is sent unless you press Send
- ✨ A feature Coollab doesn't have yet says so, with "Ask for it" to tell us you want it
- ✨ An audio input that can't be opened, or stops (unplugged, taken by another app, refused by the system's privacy settings), says so over the preview, with what to do
- ✨ A node file that loads with a warning (an ISF version Coollab doesn't know, read as ISF 2.0) says so in the Errors window, and a node folder that can't be watched too
- ✨ Emoji are drawn in colour everywhere in the interface
- ✨ An ISF shader that loads an image by an absolute path, which works only on the computer it was written on, says so
- ✨ After a hard crash, the log offered for the report now goes up to its very last line
- ✨ A video with no frame rate says so in the Errors window, as long as it plays (at 30 fps)
- 🤏 Menu items that can't run right now are greyed out, saying why on hover, as in the command palette
- ✨ Coollab writes a log file per session (Windows: `%LOCALAPPDATA%\Coollab2\logs`), with the build, the machine, the GPU, every action and what the libraries it uses print - what a bug report needs. `log.read` and `log.reveal` for agents and the palette
- ✨ F shows the selected nodes, or the whole graph when nothing is selected, and Home always the whole graph, moving the canvas there smoothly
- 🐛 When the graphics driver resets (a driver update, a GPU crash), the preview comes back on its own instead of staying empty until your next edit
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
- 🤏 Closing Coollab while an image is still being exported asks first instead of losing it - keep working, quit anyway, or quit once the export is done - and the window disappears at once even when settings are still being saved
- ✨ Screen readers: menus and panels describe themselves through AccessKit (the node canvas doesn't yet)
- ✨ Scripting: tools and AI agents can drive the editor over HTTP and MCP - run any command, take screenshots, read what's on screen and click it, and follow every command run and every background job with its progress as it happens
- ✨ Packages for every platform: a zip for Windows, a signed and notarized app for macOS (Apple Silicon and Intel in one download), and a Flatpak or a tarball for Linux
- ✨ App icon on every platform, in the taskbar, the Dock and the Linux app menus
- 🤏 If Coollab can't start, it says why in a message box instead of closing silently
- 🤏 When your project is too heavy for your computer and the preview stays slow, a quiet message names the nodes that cost the most, and one click shows on every node what it costs the frame - the "Performance" toggle above the graph
- 🤏 When Coollab's interface freezes for a moment, it says so and offers to send us what it was doing, so we can fix it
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
- 🤏 A CSV's `position x` / `position y` (or `color r` / `g` / `b` / `a`) columns are imported as one position or colour column
- ✨ Tables can hold true / false values, shown as checkboxes
- ✨ Wire a table into an input that takes one value, and the node runs once per row, giving a table back: the wire shows double
- 🟦 Table nodes: Keep the first rows, Sort (by a column, ascending or descending), Filter (keeps the rows a scene you pick says yes to), Add columns (joins two tables row by row). Sorting a big table never stalls a frame
- 🐛 The images an ISF shader reads, and passes it hands to each other, are no longer converted to 16-bit floats on the way: they arrive as they are, at no cost
- 🐛 A 3D model's normal maps, and the colours of its smaller mip levels, are read as what they are: an opaque material's labels no longer turn black in the distance
- 🐛 A 3D model's environment image (a JPEG or a PNG) lights it with its real colours instead of washed-out ones
- 🤏 Half-transparent pixels show in the preview as they would over black, computed in linear light
