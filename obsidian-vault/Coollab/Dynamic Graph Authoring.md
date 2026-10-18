Building a [[Compiler]] `DataGraph` from nodes chosen at *runtime* (what the [[Editor]]'s canvas does) rather than written out in Rust. The authoring API assumes the latter, and the difference is now blocking.

- `DataGraph::add_node<N>` is generic over the concrete node type and hands back a statically-typed handle. That only works today because every node in the library happens to be a `DtnIsf` - the editor picks the node at runtime, but the *type* is still known at compile time. Two things are missing before the nodes menu can offer anything else:
	- No name -> constructor registry exists anywhere. Every builtin node (`DtnLoadImage`, `DtnResizeImage`, `DtnFlatColorImage`, `DtnMathExpression`, [[Text]], constants, ...) is only constructible by writing its Rust type. The "Nodes for the first pass" list in [[Editor]] is exactly the set that needs one.
	- No way to `add_node` a `Box<dyn ErasedDataNode>` and get a producer handle back. `ErasedDataNode` can *expand* dynamically but cannot be *added* dynamically, so the erased form is useless to a graph builder.
	- Both are needed together: a registry that returns `Box<dyn ErasedDataNode>` is no use if the graph cannot accept one.
- `DataGraph` exposes no `nodes_mut()`, so a node has to be fully wired *before* `add_node` - afterwards you hold a handle, not the node. Every dynamic builder therefore has to pre-sort its nodes topologically, and a forward reference becomes inexpressible rather than merely invalid. Fine as an invariant, awkward as the only option: wiring after insertion is the natural shape when the graph is built from a user's canvas, where no order is given.
- Is the statically-typed handle worth it at this layer at all? It buys compile-time pin checking for hand-written graphs (the graph tests), and costs the ability to build a graph from data. Maybe both, with the erased path checking at connect time like `InputPinView::connect_dyn` already does?

Friction met in `173-Editor Graph Preview.md`.
