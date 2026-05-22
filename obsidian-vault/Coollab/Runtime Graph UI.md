Users could create a [[Runtime Graph]] manually / via a UI in the software. This could be very cool for techy people to allow them to create custom things. Also [[Lua]] nodes could generate bits of a Runtime Graph. And also while we wait for the full Coollab nodes to be back, this could be a compromise in the mean time, and also a simpler thing to test nodes libraries for me. Also I could use this to implement some features instead of hardcoding them in rust: for example the [[Color Gradient]] texture could be defined as a compute pass (i.e. a single runtime node, with some compute shader code. We can create that from the software UI, then save it to a file, and that will be our standard "gradient" node).

For the communication I could say that this is the [[TouchDesigner]] layer of the software, and that Coollab adds another layer of abstraction and simplification on top of that. But expert users can also use the low-level layer.

For the exposed UI of their custom "node", I don't think I let them do too much customization with HTML/CSS (at least for now). Just the standard Variable widgets will do fine. [[Custom UI for nodes with HTML, CSS]]

When they write a Shader node, I could auto-detect all the bind groups declared in the shader code, and generate a pin on the node for each binding in each bind group

And in the Runtime Graph we can preview the output of each node! (maybe Buffer is tricky, but all the images and texture1d can be done easily!)