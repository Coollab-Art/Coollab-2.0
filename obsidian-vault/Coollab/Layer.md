
Layers are a bit ambiguous, but we can always use groups / folders to disambiguate (I think)

- Open, from `135-Dtn Nodes and Compiler Phases.md`: is a layer stack **a `DataNode` inside a graph**, or **a higher-level format that expands *to* a `DataGraph`**? Both readings are in the notes. Leaning "a `DataNode` with an image output" - that is what makes layers-inside-nodes-inside-layers compose, and it needs no new mechanism now that a composite node can expand into many nodes. The old linker (`link.rs`) is deleted (`214-Scene Formats.md`); whichever way it goes is a new Coollab scene format in `coollab-formats`. (`compile_switcher.rs` was deleted rather than revived - the [[Image Switcher (Launchpad Node)]] no longer waits on this.) See [[Compiler]].
