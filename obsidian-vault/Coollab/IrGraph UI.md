Users could create an [[IrGraph and OpList|IrGraph]] manually / via a UI in the software. This could be very cool for techy people to allow them to create custom things. Also [[Lua]] nodes could generate bits of an IrGraph. And also while we wait for the full Coollab nodes to be back, this could be a compromise in the mean time, and also a simpler thing to test nodes libraries for me. Also I could use this to implement some features instead of hardcoding them in rust: for example the [[Color Gradient]] texture could be defined as a compute pass (i.e. a single operation, with some compute shader code. We can create that from the software UI, then save it to a file, and that will be our standard "gradient" node).

For the communication I could say that this is the [[TouchDesigner]] layer of the software, and that Coollab adds another layer of abstraction and simplification on top of that. But expert users can also use the low-level layer.

For the exposed UI of their custom "node", I don't think I let them do too much customization with HTML/CSS (at least for now). Just the standard Variable widgets will do fine. [[Custom UI for nodes with HTML, CSS]]

When they write a Shader node, I could auto-detect all the bind groups declared in the shader code, and generate a pin on the node for each binding in each bind group

And in the IrGraph we can preview the output of each node! (maybe Buffer is tricky, but all the images and texture1d can be done easily!)

The UI needs an **"add optional pin" affordance**. An optional pin is modelled `Option<InputPin<T>>`, where `None` means the pin genuinely does not exist and the executor falls back to the input's identity - so it is skipped in pin enumeration, which means the editor cannot show it and `plug_unwired_value_inputs_with_variables` cannot offer it as a [[Variable]]. Today the only way to add one is a `set_<field>` call in Rust. Affects the whole family: a render pass's `vertex_start` / `instance_start` / `instance_end` / `index_buffer` / `depth_stencil_attachment`, the [[Sampler]]'s three address modes, and both attachment clear values. See `136-DataNode Derive.md` for why absence is spelled `None` rather than "an unplugged pin means use the default".

Every node in an IrGraph runs, consumers or not, so a user building one by hand must remove the nodes they don't want rather than leave them unconnected. The UI should say so - a warning on a node whose outputs feed nothing, until [[Dead-Code Elimination]] prunes the pure ones.
