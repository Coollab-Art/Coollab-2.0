A [[CPU Nodes|CPU node]] producing a flat single-color image. Today it exists only as the magenta unwired-pin fallback the ISF compiler wires in - its color is now a `Pin<Color>` defaulting to a `Constant<Color>` source (see `88-FlatColor Color Pin.md`).

- Expose it as a user-droppable node in the editor: a wireable color input (defaulting to a Constant the user can edit), outputting an image. The runtime + pin plumbing is already done; this is editor/UI work only.
