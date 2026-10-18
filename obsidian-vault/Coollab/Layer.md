
Layers are a bit ambiguous, but we can always use groups / folders to disambiguate (I think)

- Open, from `135-Dtn Nodes and Compiler Phases.md`: is a layer stack **a `DataNode` inside a graph**, or **a higher-level format that expands *to* a `DataGraph`**? Both readings are in the notes. Leaning "a `DataNode` with an image output" - that is what makes layers-inside-nodes-inside-layers compose, and it needs no new mechanism now that a composite node can expand into many nodes. The linker (`link.rs`) is commented out pending this, so whichever way it goes is a rewrite of that file rather than a patch. (`compile_switcher.rs` was deleted rather than revived - the [[Switcher]] no longer waits on this.) See [[Compiler]].
